#include "CoreClient.h"

#include <QTcpServer>
#include <QTcpSocket>
#include <QTemporaryDir>
#include <QtTest>

using namespace Qt::StringLiterals;

class tst_core : public QObject
{
    Q_OBJECT

private slots:
    void init()
    {
        m_folder = std::make_unique<QTemporaryDir>();
        QString error;
        m_core = CoreClient::open(m_folder->path(), &error);
        QVERIFY2(m_core, qPrintable(error));
        QVERIFY(m_origin.listen(QHostAddress::LocalHost));
    }

    void cleanup()
    {
        m_core.reset();
        m_origin.close();
    }

    void aRequestBecomesARow()
    {
        const quint16 proxy = startListening();
        QSignalSpy changed(m_core.get(), &CoreClient::viewChanged);
        const auto client = ask(proxy);
        QVERIFY(m_origin.waitForNewConnection(5000));
        QTcpSocket *server = m_origin.nextPendingConnection();
        QVERIFY(server->waitForReadyRead(5000));
        server->write("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 2\r\n\r\nok");
        QTRY_COMPARE(m_core->count(), 1);
        QCOMPARE(changed.last().first().toLongLong(), 1);
        QTRY_COMPARE(m_core->page(0, 1).value(0).state, HistoryRow::Done);
        const HistoryRow row = m_core->page(0, 1).first();
        QCOMPARE(row.host, u"127.0.0.1"_s);
        QCOMPARE(row.url, u"http://127.0.0.1:%1/a"_s.arg(m_origin.serverPort()));
        QCOMPARE(row.status, 200);
        QCOMPARE(row.mime, u"HTML"_s);
        QCOMPARE(m_core->position(row.id), 0);

        QSignalSpy ready(m_core.get(), &CoreClient::messageReady);
        const quint64 request = m_core->loadMessage(row.id, true);
        QVERIFY(ready.wait(5000));
        QCOMPARE(ready.first().at(0).toULongLong(), request);
        QCOMPARE(ready.first().at(1).toBool(), true);
        QCOMPARE(ready.first().at(2).value<MessageView>().body, QByteArray("ok"));
        QVERIFY(m_core->copyAsCurl(row.id).startsWith(u"curl "_s));
    }

    void aBusyPortIsTold()
    {
        QSignalSpy spy(m_core.get(), &CoreClient::listening);
        QCOMPARE(m_core->listen({u"127.0.0.1:%1"_s.arg(m_origin.serverPort())}), QString());
        QVERIFY(spy.wait(5000));
        QCOMPARE(m_core->listeners().first().error, u"Port %1 is already in use"_s.arg(m_origin.serverPort()));
        QVERIFY(m_core->listen({u"nonsense"_s}).contains(u"nonsense"_s));
    }

    void projectsAreOpenedAndErrorsTold()
    {
        m_core->addSamples(20);
        QTRY_COMPARE(m_core->count(), 20);
        QVERIFY(m_core->isTemporary());
        const QString path = m_folder->filePath(u"Dự án.semi"_s);
        QSignalSpy opened(m_core.get(), &CoreClient::projectOpened);
        m_core->saveAs(path);
        QVERIFY(opened.wait(5000));
        QCOMPARE(m_core->projectPath(), path);
        QVERIFY(!m_core->isTemporary());

        QSignalSpy failed(m_core.get(), &CoreClient::failed);
        const quint64 request = m_core->openProject(m_folder->filePath(u"missing.semi"_s));
        QVERIFY(failed.wait(5000));
        QCOMPARE(failed.first().first().toULongLong(), request);
        QCOMPARE(m_core->projectPath(), path);
    }

    void aFilterNarrowsTheView()
    {
        m_core->addSamples(20);
        QTRY_COMPARE(m_core->count(), 20);
        HistoryFilter filter;
        filter.text = u"robots"_s;
        m_core->setView(filter);
        QTRY_COMPARE(m_core->count(), 1);
        QSignalSpy failed(m_core.get(), &CoreClient::filterFailed);
        filter.regex = true;
        filter.text = u"("_s;
        m_core->setView(filter);
        QVERIFY(failed.wait(5000));
        QCOMPARE(m_core->count(), 1);
    }

    void aHeldRequestIsShownAndChanged()
    {
        const quint16 proxy = startListening();
        InterceptRules rules;
        rules.enabled = true;
        m_core->setIntercept(rules);
        const auto client = ask(proxy);
        QTRY_COMPARE(m_core->held().size(), 1);
        const HeldMessage held = m_core->held().first();
        QCOMPARE(held.method, u"GET"_s);
        QVERIFY(held.url.endsWith(u"/a"_s) && !held.response);
        QCOMPARE(m_core->heldContent(held.id), QByteArray("GET /a HTTP/1.1\r\n\r\n"));
        m_core->forward(held.id, QByteArray("GET /changed HTTP/1.1\r\n\r\n"));
        QVERIFY(m_origin.waitForNewConnection(5000));
        QTcpSocket *server = m_origin.nextPendingConnection();
        QVERIFY(server->waitForReadyRead(5000));
        QCOMPARE(server->readAll(), QByteArray("GET /changed HTTP/1.1\r\n\r\n"));
        QTRY_VERIFY(m_core->held().isEmpty());
    }

    void theRepeaterAnswers()
    {
        QSignalSpy added(m_core.get(), &CoreClient::repeaterTabAdded), done(m_core.get(), &CoreClient::repeaterDone);
        RepeaterRequest request;
        request.target = {u"127.0.0.1"_s, m_origin.serverPort(), false, false, {}};
        request.request = QByteArray("GET /\0 HTTP/1.1\r\n\r\n", 19);
        request.id = m_core->addRepeaterTab(request);
        QCOMPARE(added.count(), 1);
        m_core->repeat(request, {});
        QVERIFY(m_origin.waitForNewConnection(5000));
        QTcpSocket *server = m_origin.nextPendingConnection();
        QVERIFY(server->waitForReadyRead(5000));
        QCOMPARE(server->readAll(), request.request);
        server->write("HTTP/1.1 418 No\r\nContent-Length: 0\r\n\r\n");
        QVERIFY(done.wait(5000));
        QCOMPARE(done.first().first().toULongLong(), request.id);
        const QList<quint64> entries = m_core->repeaterEntries(request.id);
        QCOMPARE(entries, QList<quint64>{done.first().last().toULongLong()});
        QCOMPARE(m_core->repeaterEntry(entries.first()).status, 418);
        QCOMPARE(m_core->repeaterTabs().first().request, request.request);
        QCOMPARE(m_core->repeaterTabs().first().name, u"1"_s);
    }

    void scopeAndCodecs()
    {
        QVERIFY(m_core->isInScope(u"https://a.test/"_s));
        const QList<ScopeRule> rules{{true, true, u"b.test"_s, false}};
        m_core->setScope(rules);
        QCOMPARE(m_core->scope(), rules);
        QVERIFY(!m_core->isInScope(u"https://a.test/"_s) && m_core->isInScope(u"https://b.test/"_s));
        QVERIFY(CoreClient::scopeProblem({true, true, u"("_s, true}).contains(u"character"_s));
        QVERIFY(CoreClient::scopeProblem(rules.first()).isEmpty());
        QCOMPARE(CoreClient::encode(Codec::Base64, "a\xff"), QByteArray("Yf8="));
        QString error;
        QCOMPARE(CoreClient::decode(Codec::Base64, "Yf8=", &error), QByteArray("a\xff"));
        QVERIFY(error.isEmpty());
        CoreClient::decode(Codec::Hex, "zz", &error);
        QVERIFY(error.contains(u"hex"_s));
    }

    void itCanGoWhileSomethingIsRunning()
    {
        const quint16 proxy = startListening();
        const auto client = ask(proxy);
        QVERIFY(m_origin.waitForNewConnection(5000)); // It is never answered.
        std::thread rows([this] { m_core->addSamples(500); });
        rows.join();
        m_core->loadMessage(1, true);
        m_core.reset();
        QTest::qWait(50); // Anything that still came now would find nobody.
    }

private:
    quint16 startListening()
    {
        QSignalSpy spy(m_core.get(), &CoreClient::listening);
        m_core->listen({u"127.0.0.1:0"_s});
        return spy.wait(5000) ? m_core->listeners().first().port : 0;
    }

    std::unique_ptr<QTcpSocket> ask(quint16 proxy)
    {
        auto client = std::make_unique<QTcpSocket>();
        client->connectToHost(QHostAddress(QHostAddress::LocalHost), proxy);
        if (!client->waitForConnected(5000))
            qWarning("the proxy does not answer");
        client->write("GET http://127.0.0.1:" + QByteArray::number(m_origin.serverPort()) + "/a HTTP/1.1\r\n\r\n");
        client->flush();
        return client;
    }

    std::unique_ptr<QTemporaryDir> m_folder;
    std::unique_ptr<CoreClient> m_core;
    QTcpServer m_origin;
};

QTEST_GUILESS_MAIN(tst_core)
#include "tst_core.moc"

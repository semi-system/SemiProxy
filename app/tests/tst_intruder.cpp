#include "AppSettings.h"
#include "AttackWindow.h"
#include "CoreClient.h"
#include "HistoryPage.h"
#include "IntruderPage.h"
#include "IntruderTab.h"
#include "MainWindow.h"
#include "MessageEditor.h"
#include "MessagePane.h"
#include "PayloadPanel.h"
#include "RepeaterPage.h"
#include "Tokens.h"

#include <QClipboard>
#include <QComboBox>
#include <QLineEdit>
#include <QMessageBox>
#include <QPlainTextEdit>
#include <QPushButton>
#include <QSettings>
#include <QTableView>
#include <QTcpServer>
#include <QTcpSocket>
#include <QTemporaryDir>
#include <QListWidget>
#include <QMenu>
#include <QDialog>
#include <QTimer>
#include <QtTest>

using namespace Qt::StringLiterals;

// Knows one user, and answers as slowly as it is told to.
class Origin : public QTcpServer
{
public:
    Origin()
    {
        listen(QHostAddress::LocalHost);
        connect(this, &QTcpServer::newConnection, this, [this] {
            while (QTcpSocket *socket = nextPendingConnection()) {
                connect(socket, &QTcpSocket::readyRead, this, [socket] {
                    // Requests without a body, several of them maybe.
                    for (const QByteArray &request : socket->readAll().split('\n')) {
                        if (!request.startsWith("GET "))
                            continue;
                        const bool known = request.contains("user=admin");
                        const QByteArray body = known ? "token=abc123;" : "unknown user";
                        socket->write(QByteArray("HTTP/1.1 ") + (known ? "200 OK" : "404 Not Found") + "\r\nContent-Length: " + QByteArray::number(body.size()) + "\r\n\r\n" + body);
                    }
                });
                connect(socket, &QTcpSocket::disconnected, socket, &QObject::deleteLater);
            }
        });
    }
};

class tst_intruder : public QObject
{
    Q_OBJECT

private slots:
    void initTestCase()
    {
        applyTheme(*qApp, Theme::Graphite);
        QSettings::setDefaultFormat(QSettings::IniFormat);
        QSettings::setPath(QSettings::IniFormat, QSettings::UserScope, m_settings.path());
    }

    void init()
    {
        QSettings().clear();
        AppSettings settings;
        settings.listeners = {u"127.0.0.1:0"_s};
        settings.save();
        m_folder = std::make_unique<QTemporaryDir>();
        QString error;
        m_core = CoreClient::open(m_folder->path(), &error);
        QVERIFY2(m_core, qPrintable(error));
        m_window = std::make_unique<MainWindow>(m_core.get());
        m_window->start();
        m_window->show();
        QVERIFY(QTest::qWaitForWindowActive(m_window.get()));
    }

    void cleanup()
    {
        m_window.reset();
        m_core.reset();
    }

    void aRowGoesToTheIntruder()
    {
        m_core->addSamples(20);
        QTRY_COMPARE(m_core->count(), 20);
        m_window->findChild<HistoryPage *>(u"history"_s)->findChild<QTableView *>()->selectRow(5);
        QTest::keyClick(m_window.get(), Qt::Key_I, Qt::ControlModifier);
        QCOMPARE(page()->tabs().size(), 1);
        QVERIFY(m_window->tabTexts().value(MainWindow::Intruder).contains(u'•'));
        // What may be worth attacking is marked already.
        const QByteArray request = page()->tabs().first()->requestPane()->editor()->bytes();
        QVERIFY(request.startsWith("GET /api/v1/products?page=§1§&sort=§price§ HTTP/1.1\r\n"));
        QVERIFY(request.contains("Cookie: session=§example-session§\r\n"));
        QVERIFY(page()->tabs().first()->infoText().contains(u"no payloads"_s));
    }

    void placesAreMarkedByHand()
    {
        IntruderTab *tab = newTab("GET /?a=1&b=2 HTTP/1.1\r\n\r\n");
        button(tab, u"clear"_s)->click();
        QCOMPARE(text(tab), QByteArray("GET /?a=1&b=2 HTTP/1.1\r\n\r\n"));
        QVERIFY(tab->infoText().contains(u'§'));
        tab->requestPane()->editor()->send(SCI_SETSEL, 8, 9);
        button(tab, u"add"_s)->click();
        QCOMPARE(text(tab), QByteArray("GET /?a=§1§&b=2 HTTP/1.1\r\n\r\n"));
        button(tab, u"auto"_s)->click();
        QCOMPARE(text(tab), QByteArray("GET /?a=§1§&b=§2§ HTTP/1.1\r\n\r\n"));
    }

    void anAttackShowsItsResults()
    {
        IntruderTab *tab = newTab("GET /?user=x HTTP/1.1\r\n\r\n");
        items(tab, u"root\nadmin\nguest"_s);
        QTRY_COMPARE(tab->infoText(), u"4 requests"_s);
        grep(tab).at(1)->setPlainText(u"token"_s);
        grep(tab).at(2)->setPlainText(u"token=(\\w+)"_s);
        button(tab, u"start"_s)->click();
        QCOMPARE(page()->windows().size(), 1);
        AttackWindow *window = page()->windows().first();
        QTRY_VERIFY(window->statusText().startsWith(u"Finished: 4 of 4"_s));
        const QAbstractItemModel *model = window->findChild<QTableView *>()->model();
        QTRY_COMPARE(model->rowCount(), 4);
        QStringList names;
        for (int i = 0; i < model->columnCount(); ++i)
            names << model->headerData(i, Qt::Horizontal).toString();
        QCOMPARE(names, QStringList({u"#"_s, u"Payload"_s, u"Status"_s, u"Length"_s, u"Time"_s, u"First byte"_s, u"token"_s, u"token=(\\w+)"_s, u"Error"_s}));
        const auto cell = [&](int row, int column) { return model->index(row, column).data().toString(); };
        QCOMPARE(cell(2, 1), u"admin"_s);
        QCOMPARE(cell(2, 2), u"200"_s);
        QCOMPARE(cell(2, 6), u"✓"_s);
        QCOMPARE(cell(2, 7), u"abc123"_s);
        QCOMPARE(cell(1, 2), u"404"_s);

        window->findChild<QTableView *>()->selectRow(2);
        const auto shown = [&](const QString &pane) { return window->findChild<MessagePane *>(pane)->editor()->bytes(); };
        QTRY_COMPARE(shown(u"requestPane"_s), QByteArray("GET /?user=admin HTTP/1.1\r\n\r\n"));
        QTRY_VERIFY(shown(u"responsePane"_s).endsWith("token=abc123;"));
        window->findChild<QTableView *>()->sortByColumn(2, Qt::AscendingOrder);
        QTRY_COMPARE(cell(0, 1), u"admin"_s);
        window->findChild<QLineEdit *>(u"filter"_s)->setText(u"gue"_s);
        QTRY_COMPARE(model->rowCount(), 1);
        window->close();
        QTRY_VERIFY(page()->windows().isEmpty());
        // They stay in the project.
        QCOMPARE(m_core->attacks().size(), 1);
        AttackWindow *again = page()->showAttack(m_core->attacks().first().id);
        QTRY_COMPARE(again->findChild<QTableView *>()->model()->rowCount(), 4);
    }

    void anAttackIsPausedAndStopped()
    {
        IntruderTab *tab = newTab("GET /?user=x HTTP/1.1\r\n\r\n");
        QJsonObject set = PayloadPanel::emptySet();
        set[u"source"_s] = QJsonObject{{u"kind"_s, u"null"_s}, {u"count"_s, QJsonValue()}};
        tab->payloads()->show(set);
        emit tab->payloads()->changed();
        QTRY_COMPARE(tab->infoText(), u"As many requests as you like"_s);
        button(tab, u"start"_s)->click();
        AttackWindow *window = page()->windows().first();
        const auto sent = [&] { return m_core->attack(window->id()).sent; };
        QTRY_VERIFY(sent() > 10);
        button(window, u"pause"_s)->click();
        QTRY_VERIFY(window->statusText().startsWith(u"Paused"_s));
        QTest::qWait(100);
        const quint64 before = sent();
        QTest::qWait(100);
        QCOMPARE(sent(), before);
        QCOMPARE(button(window, u"pause"_s)->text(), u"Resume"_s);
        button(window, u"pause"_s)->click();
        QTRY_VERIFY(sent() > before);
        // Closing the window ends it, but not without a question.
        answer(u"Cancel"_s);
        window->close();
        QVERIFY(window->isVisible());
        const quint64 id = window->id();
        answer(u"Stop"_s);
        window->close();
        QTRY_VERIFY(page()->windows().isEmpty());
        QTRY_COMPARE(m_core->attack(id).phase, AttackInfo::Stopped);
    }

    void positionsAreColoured()
    {
        IntruderTab *tab = newTab("GET /?a=1&b=2 HTTP/1.1\r\n\r\n");
        MessageEditor *editor = tab->requestPane()->editor();
        const auto coloured = [&](int at) { return editor->send(SCI_INDICATORALLONFOR, uptr_t(at)) != 0; };
        // Both signs belong to it, and each of them is two bytes long.
        QTRY_VERIFY(coloured(8) && coloured(12));
        QVERIFY(!coloured(7) && !coloured(13));
        button(tab, u"clear"_s)->click();
        QTRY_VERIFY(!coloured(8));
    }

    void payloadsAreCollected()
    {
        IntruderTab *tab = newTab("GET /?a=1 HTTP/1.1\r\n\r\n");
        PayloadPanel *panel = tab->payloads();
        auto *list = panel->findChild<QPlainTextEdit *>();
        QApplication::clipboard()->setText(u"one\r\ntwo\r\none\r\n"_s);
        button(panel, u"paste"_s)->click();
        QTRY_COMPARE(panel->payloadCountText(), u"3"_s);
        button(panel, u"deduplicate"_s)->click();
        QCOMPARE(list->toPlainText(), u"one\ntwo"_s);
        panel->findChild<QLineEdit *>(u"item"_s)->setText(u"three"_s);
        button(panel, u"addItem"_s)->click();
        QCOMPARE(list->toPlainText(), u"one\ntwo\nthree"_s);
        list->moveCursor(QTextCursor::End);
        button(panel, u"remove"_s)->click();
        QCOMPARE(list->toPlainText(), u"one\ntwo"_s);
        list->moveCursor(QTextCursor::Start);
        button(panel, u"remove"_s)->click();
        QCOMPARE(list->toPlainText(), u"two"_s);
        button(panel, u"clearItems"_s)->click();
        for (QAction *action : button(panel, u"lists"_s)->menu()->actions()) {
            if (action->text().startsWith(u"Digits"_s))
                action->trigger();
        }
        QTRY_COMPARE(panel->payloadCountText(), u"10"_s);
        QTRY_COMPARE(tab->infoText(), u"11 requests"_s);
    }

    void placesAreNamedAfterWhatIsInThem()
    {
        // The last byte of these letters is also the last one of the sign.
        IntruderTab *tab = newTab("GET /?city=x&user=anna HTTP/1.1\r\n\r\n");
        tab->requestPane()->editor()->send(SCI_SETSEL, 0, 0);
        QJsonObject config = tab->config();
        config[u"request"_s] = QString::fromLatin1(QByteArray("GET /?city=§françois§&user=§anna§ HTTP/1.1\r\n\r\n").toBase64());
        config[u"kind"_s] = u"pitchfork"_s;
        m_core->addIntruderTab({}, config);
        const auto *position = page()->tabs().last()->findChild<QComboBox *>(u"position"_s);
        QStringList names;
        for (int i = 0; i < position->count(); ++i)
            names << position->itemText(i);
        QVERIFY2(names.contains(u"1 – françois"_s) && names.contains(u"2 – anna"_s), qPrintable(names.join(u'|')));
    }

    void rulesStayWithoutPayloads()
    {
        IntruderTab *tab = newTab("GET /?a=1 HTTP/1.1\r\n\r\n");
        QVERIFY(!tab->payloads()->set()[u"encode"_s].toString().isEmpty());
        QJsonObject set = PayloadPanel::emptySet();
        set[u"steps"_s] = QJsonArray{QJsonObject{{u"kind"_s, u"lower"_s}}};
        set[u"encode"_s] = QString();
        tab->payloads()->show(set);
        emit tab->payloads()->changed();
        page()->saveAll();
        const QString path = m_folder->filePath(u"rules.semi"_s);
        m_core->saveAs(path);
        QTRY_VERIFY(!m_core->isTemporary());
        m_core->newProject();
        QTRY_COMPARE(page()->count(), 0);
        m_core->openProject(path);
        QTRY_COMPARE(page()->count(), 1);
        QCOMPARE(page()->tabs().first()->payloads()->set(), set);
    }

    void aListIsLoadedFromAFile()
    {
        QTemporaryDir folder;
        const auto write = [&](const QString &name, const QByteArray &bytes) {
            QFile file(folder.filePath(name));
            return file.open(QFile::WriteOnly) && file.write(bytes) == bytes.size();
        };
        PayloadPanel panel;
        QVERIFY(write(u"small"_s, "a\r\nb\n"));
        QVERIFY(panel.loadItems(folder.filePath(u"small"_s)).isEmpty());
        QCOMPARE(panel.set()[u"source"_s][u"items"_s].toArray(), QJsonArray({u"a"_s, u"b"_s}));
        QVERIFY(panel.loadItems(folder.filePath(u"missing"_s)).contains(u"cannot be read"_s));
        QVERIFY(write(u"large"_s, QByteArray(9 << 20, 'x')));
        QVERIFY(panel.loadItems(folder.filePath(u"large"_s)).contains(u"too large"_s));
        QCOMPARE(panel.set()[u"source"_s][u"items"_s].toArray().size(), 2);
    }

    void largeNumbersAreCounted()
    {
        PayloadPanel panel;
        QJsonObject set = PayloadPanel::emptySet();
        set[u"source"_s] = QJsonObject{{u"kind"_s, u"numbers"_s}, {u"from"_s, qint64(84900000000)}, {u"to"_s, qint64(84900000009)}, {u"step"_s, 1}, {u"digits"_s, 0}};
        panel.show(set);
        QCOMPARE(panel.set(), set);
        QCOMPARE(panel.payloadCountText(), u"10"_s);
    }

    void rulesChangePayloads()
    {
        PayloadPanel panel;
        const auto steps = [&] { return panel.set()[u"steps"_s].toArray(); };
        const auto inDialog = [&](const QString &id, const QString &kind, const QString &text) {
            QTimer::singleShot(0, this, [=] {
                QWidget *dialog = QApplication::activeModalWidget();
                dialog->findChild<QComboBox *>(u"kind"_s)->setCurrentText(kind);
                if (!text.isEmpty())
                    dialog->findChild<QLineEdit *>(u"text"_s)->setText(text);
                qobject_cast<QDialog *>(dialog)->accept();
            });
            button(&panel, id)->click();
        };
        inDialog(u"addRule"_s, u"Add prefix"_s, u"id-"_s);
        inDialog(u"addRule"_s, u"Hash"_s, {});
        QCOMPARE(steps(), QJsonArray({QJsonObject{{u"kind"_s, u"prefix"_s}, {u"text"_s, u"id-"_s}},
                                      QJsonObject{{u"kind"_s, u"hash"_s}, {u"name"_s, u"MD5"_s}}}));
        button(&panel, u"ruleUp"_s)->click();
        QCOMPARE(steps().first()[u"kind"_s].toString(), u"hash"_s);
        button(&panel, u"ruleDown"_s)->click();
        panel.findChild<QListWidget *>(u"rules"_s)->item(1)->setCheckState(Qt::Unchecked);
        QCOMPARE(steps().last()[u"off"_s].toBool(), true);
        panel.findChild<QListWidget *>(u"rules"_s)->setCurrentRow(0);
        inDialog(u"editRule"_s, u"Add suffix"_s, u"-end"_s);
        QCOMPARE(steps().first().toObject(), (QJsonObject{{u"kind"_s, u"suffix"_s}, {u"text"_s, u"-end"_s}}));
        button(&panel, u"removeRule"_s)->click();
        QCOMPARE(steps().size(), 1);
    }

    void severalSetsForSeveralPlaces()
    {
        IntruderTab *tab = newTab("GET /?a=1&b=2 HTTP/1.1\r\n\r\n");
        items(tab, u"x\ny"_s);
        tab->findChild<QComboBox *>()->setCurrentIndex(3); // Cluster bomb
        QTRY_VERIFY(tab->infoText().contains(u"no payloads"_s));
        tab->chooseSet(1);
        items(tab, u"1\n2\n3"_s);
        QTRY_COMPARE(tab->infoText(), u"7 requests"_s);
        tab->chooseSet(0);
        QCOMPARE(tab->payloads()->findChild<QPlainTextEdit *>()->toPlainText(), u"x\ny"_s);
    }

    void everythingComesBack()
    {
        IntruderTab *tab = newTab("GET /?a=1 HTTP/1.1\r\nX: \xff\r\n\r\n");
        QJsonObject set = PayloadPanel::emptySet();
        set[u"source"_s] = QJsonObject{{u"kind"_s, u"numbers"_s}, {u"from"_s, 5}, {u"to"_s, 50}, {u"step"_s, 5}, {u"digits"_s, 4}};
        set[u"steps"_s] = QJsonArray{QJsonObject{{u"kind"_s, u"prefix"_s}, {u"text"_s, u"id-"_s}}, QJsonObject{{u"kind"_s, u"hash"_s}, {u"name"_s, u"MD5"_s}}};
        tab->payloads()->show(set);
        QCOMPARE(tab->payloads()->set(), set);
        emit tab->payloads()->changed();
        page()->rename(0, u"ids"_s);
        const QJsonObject before = tab->config();
        page()->saveAll();
        const QString path = m_folder->filePath(u"one.semi"_s);
        m_core->saveAs(path);
        QTRY_VERIFY(!m_core->isTemporary());
        m_core->newProject();
        QTRY_COMPARE(page()->count(), 0);
        m_core->openProject(path);
        QTRY_COMPARE(page()->names(), QStringList{u"ids"_s});
        QCOMPARE(page()->tabs().first()->config(), before);
    }

    // For people to look at: PICTURES=<folder> tst_intruder pictures
    void pictures()
    {
        const QString folder = qEnvironmentVariable("PICTURES");
        if (folder.isEmpty())
            QSKIP("no folder for them");
        for (const auto &[theme, name] : {std::pair(Theme::Graphite, u"graphite"_s), std::pair(Theme::Paper, u"paper"_s)}) {
            applyTheme(*qApp, theme);
            IntruderTab *tab = newTab("GET /login?user=x&pin=1234 HTTP/1.1\r\nHost: shop.example.test\r\n\r\n");
            items(tab, u"root\nadmin\nguest\ntest\noperator"_s);
            QJsonObject set = tab->payloads()->set();
            set[u"steps"_s] = QJsonArray{QJsonObject{{u"kind"_s, u"prefix"_s}, {u"text"_s, u"corp-"_s}, {u"off"_s, true}}, QJsonObject{{u"kind"_s, u"lower"_s}}};
            tab->payloads()->show(set);
            emit tab->payloads()->changed();
            grep(tab).at(2)->setPlainText(u"token=(\\w+)"_s);
            QTRY_VERIFY(tab->infoText().contains(u"requests"_s));
            m_window->showTab(MainWindow::Intruder);
            QTest::qWait(150);
            m_window->grab().save(folder + u"/intruder-"_s + name + u".png"_s);
            button(tab, u"start"_s)->click();
            AttackWindow *window = page()->windows().last();
            QTRY_VERIFY(window->statusText().startsWith(u"Finished"_s));
            QTRY_COMPARE(window->findChild<QTableView *>()->model()->rowCount(), 11);
            window->findChild<QTableView *>()->selectRow(2);
            QTest::qWait(200);
            window->grab().save(folder + u"/attack-"_s + name + u".png"_s);
            window->close();
        }
        applyTheme(*qApp, Theme::Graphite);
    }

private:
    IntruderPage *page() const { return m_window->findChild<IntruderPage *>(); }
    static QPushButton *button(const QWidget *where, const QString &name) { return where->findChild<QPushButton *>(name); }
    static QByteArray text(const IntruderTab *tab) { return tab->requestPane()->editor()->bytes(); }
    // The one with the payloads comes first.
    static QList<QPlainTextEdit *> grep(const IntruderTab *tab) { return tab->findChildren<QPlainTextEdit *>(); }
    static void items(const IntruderTab *tab, const QString &text) { tab->payloads()->findChild<QPlainTextEdit *>()->setPlainText(text); }

    IntruderTab *newTab(const QByteArray &request)
    {
        m_window->showTab(MainWindow::Intruder);
        m_core->addIntruderTab({}, CoreClient::attackConfig({u"127.0.0.1"_s, m_origin.serverPort(), false, false, {}}, request));
        return page()->tabs().last();
    }

    // Presses this button in the next question.
    void answer(const QString &name)
    {
        auto *timer = new QTimer(this);
        connect(timer, &QTimer::timeout, this, [timer, name] {
            auto *box = qobject_cast<QMessageBox *>(QApplication::activeModalWidget());
            if (!box)
                return;
            timer->stop();
            timer->deleteLater();
            for (QAbstractButton *candidate : box->buttons()) {
                if (candidate->text().remove(u'&') == name)
                    return candidate->click();
            }
            box->reject();
        });
        timer->start(5);
    }

    QTemporaryDir m_settings;
    Origin m_origin;
    std::unique_ptr<QTemporaryDir> m_folder;
    std::unique_ptr<CoreClient> m_core;
    std::unique_ptr<MainWindow> m_window;
};

QTEST_MAIN(tst_intruder)
#include "tst_intruder.moc"

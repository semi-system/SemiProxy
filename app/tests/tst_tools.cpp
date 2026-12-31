#include "AppSettings.h"
#include "BannerBar.h"
#include "ComparerPage.h"
#include "CompareWindow.h"
#include "CoreClient.h"
#include "DecoderPage.h"
#include "Handover.h"
#include "HistoryPage.h"
#include "InterceptPage.h"
#include "MainWindow.h"
#include "MessageEditor.h"
#include "MessagePane.h"
#include "RepeaterPage.h"
#include "RepeaterTab.h"
#include "ReplacePage.h"
#include "RuleList.h"
#include "ScopePage.h"
#include "TargetDialog.h"
#include "Tokens.h"
#include "WebSocketsPage.h"

#include <QCheckBox>
#include <QLabel>
#include <QLineEdit>
#include <QMenuBar>
#include <QPushButton>
#include <QSettings>
#include <QTabWidget>
#include <QTableView>
#include <QTableWidget>
#include <QTreeView>
#include <QTcpServer>
#include <QTcpSocket>
#include <QTemporaryDir>
#include <QPointer>
#include <QSignalSpy>
#include <QTimer>
#include <QtTest>

using namespace Qt::StringLiterals;

// Answers everything in the same way, and keeps what it was sent.
class Origin : public QTcpServer
{
public:
    Origin()
    {
        listen(QHostAddress::LocalHost);
        connect(this, &QTcpServer::newConnection, this, [this] {
            QTcpSocket *socket = nextPendingConnection();
            connect(socket, &QTcpSocket::readyRead, this, [this, socket] {
                received << socket->readAll();
                socket->write(answer);
            });
            connect(socket, &QTcpSocket::disconnected, socket, &QObject::deleteLater);
        });
    }

    QByteArray answer = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 7\r\n\r\n{\"a\":1}";
    QByteArrayList received;
};

class tst_tools : public QObject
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
        m_origin = std::make_unique<Origin>();
        QString error;
        m_core = CoreClient::open(m_folder->path(), &error);
        QVERIFY2(m_core, qPrintable(error));
        m_window = std::make_unique<MainWindow>(m_core.get());
        m_window->start();
        m_window->show();
        QVERIFY(QTest::qWaitForWindowActive(m_window.get()));
        QTRY_VERIFY(!m_core->listeners().isEmpty());
    }

    void cleanup()
    {
        m_window.reset();
        m_core.reset();
        m_origin.reset();
    }

    // Intercept

    void interceptIsOffAtFirst()
    {
        m_window->showProxyTab(MainWindow::Intercept);
        QVERIFY(intercept()->emptyText().contains(u"Intercept is off"_s));
        QTest::mouseClick(button(intercept(), u"emptyAction"_s), Qt::LeftButton);
        QVERIFY(m_core->intercept().enabled);
        QVERIFY(intercept()->emptyText().contains(u"wait here"_s));
        QCOMPARE(button(intercept(), u"toggle"_s)->text(), u"Intercept on"_s);
    }

    void aRequestIsForwardedWithTheKeyboard()
    {
        turnOn();
        const auto client = visit("/first");
        QTRY_COMPARE(m_window->proxyTabText(MainWindow::Intercept), u"Intercept (1)"_s);
        QTRY_VERIFY(editor(intercept())->bytes().startsWith("GET /first HTTP/1.1\r\n"));
        QTest::keyClick(m_window.get(), Qt::Key_F, Qt::ControlModifier);
        QTRY_COMPARE(m_origin->received.size(), 1);
        QTRY_COMPARE(m_window->proxyTabText(MainWindow::Intercept), u"Intercept"_s);
        QVERIFY(editor(intercept())->bytes().isEmpty());
    }

    void whatIsTypedIsSent()
    {
        turnOn();
        const auto client = visit("/first");
        QTRY_VERIFY(editor(intercept())->bytes().startsWith("GET /first"));
        editor(intercept())->send(SCI_SETSEL, 5, 10);
        editor(intercept())->send(SCI_REPLACESEL, 0, sptr_t("other"));
        // Another one that comes meanwhile must not take the place of what is being edited.
        const auto second = visit("/second");
        QTRY_COMPARE(m_core->held().size(), 2);
        QVERIFY(editor(intercept())->bytes().startsWith("GET /other HTTP/1.1\r\n"));
        QTest::mouseClick(button(intercept(), u"forward"_s), Qt::LeftButton);
        QTRY_COMPARE(m_origin->received.size(), 1);
        QVERIFY(m_origin->received.first().startsWith("GET /other HTTP/1.1\r\n"));
        QTRY_VERIFY(editor(intercept())->bytes().startsWith("GET /second"));
    }

    void droppingAndLettingAllGo()
    {
        turnOn();
        const auto one = visit("/1"), two = visit("/2"), three = visit("/3");
        QTRY_COMPARE(m_core->held().size(), 3);
        QTest::mouseClick(button(intercept(), u"drop"_s), Qt::LeftButton);
        QTRY_COMPARE(m_core->held().size(), 2);
        // Ctrl+T works everywhere, and off means that nothing waits.
        m_window->showTab(MainWindow::Decoder);
        QTest::keyClick(m_window.get(), Qt::Key_T, Qt::ControlModifier);
        QVERIFY(!m_core->intercept().enabled);
        QTRY_COMPARE(m_origin->received.size(), 2);
        QTRY_VERIFY(m_core->held().isEmpty());
    }

    void theRulesAreRemembered()
    {
        InterceptRules rules = m_core->intercept();
        rules.responses = true;
        rules.skipStatic = false;
        intercept()->setRules(rules);
        m_window.reset();
        m_window = std::make_unique<MainWindow>(m_core.get());
        QVERIFY(m_core->intercept().responses && !m_core->intercept().skipStatic);
        QVERIFY(!m_core->intercept().enabled);
    }

    void theHistoryShowsBothVersions()
    {
        turnOn();
        const auto client = visit("/first");
        QTRY_COMPARE(m_core->held().size(), 1);
        m_core->forward(m_core->held().first().id, QByteArray("GET /changed HTTP/1.1\r\n\r\n"));
        QTRY_COMPARE(m_core->page(0, 1).value(0).state, HistoryRow::Done);
        m_window->showProxyTab(MainWindow::HttpHistory);
        QTRY_COMPARE(m_core->count(), 1);
        history()->findChild<QTableView *>()->selectRow(0);
        auto *pane = history()->findChild<MessagePane *>(u"requestPane"_s);
        QTRY_VERIFY(pane->editor()->bytes().startsWith("GET /changed"));
        QVERIFY(pane->hasVersions());
        QTest::mouseClick(button(pane, u"original"_s), Qt::LeftButton);
        QTRY_VERIFY(pane->editor()->bytes().startsWith("GET /first"));
        QVERIFY(!history()->findChild<MessagePane *>(u"responsePane"_s)->hasVersions());
    }

    // Repeater

    void aRowGoesToTheRepeaterAndBack()
    {
        const auto client = visit("/page");
        QTRY_COMPARE(m_core->page(0, 1).value(0).state, HistoryRow::Done);
        QTRY_COMPARE(m_core->count(), 1);
        history()->findChild<QTableView *>()->selectRow(0);
        QTest::keyClick(m_window.get(), Qt::Key_R, Qt::ControlModifier);
        QCOMPARE(repeater()->tabs().size(), 1);
        QCOMPARE(m_window->currentTab(), MainWindow::Proxy); // As in Burp, one stays where one is.
        QVERIFY(m_window->tabTexts().value(MainWindow::Repeater).contains(u'•'));
        m_window->showTab(MainWindow::Repeater);
        QCOMPARE(m_window->tabTexts().value(MainWindow::Repeater), u"Repeater"_s);

        RepeaterTab *tab = repeater()->tabs().first();
        QVERIFY(tab->requestPane()->editor()->bytes().startsWith("GET /page HTTP/1.1\r\n"));
        QCOMPARE(tab->target().port, m_origin->serverPort());
        QTest::keyClick(m_window.get(), Qt::Key_Space, Qt::ControlModifier);
        QTRY_COMPARE(m_origin->received.size(), 2);
        QTRY_VERIFY(tab->responsePane()->editor()->bytes().endsWith("{\n  \"a\": 1\n}"));
        QTRY_VERIFY(tab->statusText().contains(u"7 bytes"_s) && tab->statusText().contains(u"ms"_s));
    }

    void goingBackAndForthInTheHistoryOfATab()
    {
        RepeaterTab *tab = newTab("GET /one HTTP/1.1\r\n\r\n");
        QVERIFY(!button(tab, u"back"_s)->isEnabled());
        sendAndWait(tab, 1);
        tab->requestPane()->editor()->setBytes("GET /two HTTP/1.1\r\n\r\n");
        sendAndWait(tab, 2);
        QVERIFY(!button(tab, u"forth"_s)->isEnabled());
        QTest::mouseClick(button(tab, u"back"_s), Qt::LeftButton);
        QTRY_VERIFY(tab->requestPane()->editor()->bytes().startsWith("GET /one"));
        QVERIFY(button(tab, u"forth"_s)->isEnabled() && !button(tab, u"back"_s)->isEnabled());
        QTest::mouseClick(button(tab, u"forth"_s), Qt::LeftButton);
        QTRY_VERIFY(tab->requestPane()->editor()->bytes().startsWith("GET /two"));
    }

    void anAnswerThatCannotBeKeptIsNotWaitedFor()
    {
        m_origin->answer.clear();
        RepeaterTab *tab = newTab("GET / HTTP/1.1\r\n\r\n");
        QTest::mouseClick(button(tab, u"send"_s), Qt::LeftButton);
        QVERIFY(!button(tab, u"send"_s)->isEnabled());
        emit m_core->repeaterDone(m_core->repeaterTabs().last().id, 0);
        QVERIFY(button(tab, u"send"_s)->isEnabled() && tab->entryCount() == 0);
        QVERIFY(tab->statusText().contains(u"could not be kept"_s));
    }

    void aRequestCanBeCancelled()
    {
        m_origin->answer.clear();
        RepeaterTab *tab = newTab("GET / HTTP/1.1\r\n\r\n");
        QTest::mouseClick(button(tab, u"send"_s), Qt::LeftButton);
        QTRY_COMPARE(m_origin->received.size(), 1);
        QVERIFY(button(tab, u"cancel"_s)->isEnabled() && !button(tab, u"send"_s)->isEnabled());
        QTest::mouseClick(button(tab, u"cancel"_s), Qt::LeftButton);
        QVERIFY(!button(tab, u"cancel"_s)->isEnabled() && button(tab, u"send"_s)->isEnabled());
        QVERIFY(tab->statusText().contains(u"Cancelled"_s));
    }

    void whatWentWrongIsShown()
    {
        RepeaterTab *tab = newTab("GET / HTTP/1.1\r\n\r\n");
        tab->setTarget({u"does-not-exist.invalid"_s, 80, false, false, {}});
        QTest::mouseClick(button(tab, u"send"_s), Qt::LeftButton);
        QTRY_VERIFY(tab->responsePane()->noteText().contains(u"does-not-exist.invalid"_s));
    }

    void tabsAreNamedClosedAndRemembered()
    {
        newTab("GET /one HTTP/1.1\r\n\r\n");
        RepeaterTab *two = newTab("GET /two HTTP/1.1\r\n\r\n");
        QCOMPARE(repeater()->names(), QStringList({u"1"_s, u"2"_s}));
        repeater()->rename(1, u"login"_s);
        two->requestPane()->editor()->send(SCI_SELECTALL);
        two->requestPane()->editor()->replaceSelection("GET /draft HTTP/1.1\r\n\r\n");
        repeater()->close(0);
        const QString path = m_folder->filePath(u"one.semi"_s);
        repeater()->saveAll();
        m_core->saveAs(path);
        QTRY_VERIFY(!m_core->isTemporary());
        m_core->newProject();
        QTRY_VERIFY(repeater()->tabs().isEmpty());
        m_core->openProject(path);
        QTRY_COMPARE(repeater()->names(), QStringList{u"login"_s});
        QCOMPARE(repeater()->tabs().first()->requestPane()->editor()->bytes(), QByteArray("GET /draft HTTP/1.1\r\n\r\n"));
    }

    void theSwitchesOfTheMenuCount()
    {
        RepeaterTab *tab = newTab("POST / HTTP/1.1\r\nContent-Length: 1\r\n\r\nabc");
        sendAndWait(tab, 1);
        QVERIFY(m_origin->received.last().contains("Content-Length: 3\r\n"));
        for (QAction *action : m_window->menuBar()->actions()[2]->menu()->actions()) {
            if (action->text().contains(u"Content-Length"_s))
                action->trigger();
        }
        sendAndWait(tab, 2);
        QVERIFY(m_origin->received.last().contains("Content-Length: 1\r\n"));
    }

    void whatIsChosenCanBeEncoded()
    {
        RepeaterTab *tab = newTab("GET /?q=a b&c HTTP/1.1\r\n\r\n");
        MessageEditor *editor = tab->requestPane()->editor();
        editor->setFocus();
        editor->send(SCI_SETSEL, 8, 13);
        QTest::keyClick(editor, Qt::Key_U, Qt::ControlModifier);
        QCOMPARE(editor->bytes(), QByteArray("GET /?q=a%20b%26c HTTP/1.1\r\n\r\n"));
        QTest::keyClick(editor, Qt::Key_U, Qt::ControlModifier | Qt::ShiftModifier);
        QCOMPARE(editor->bytes(), QByteArray("GET /?q=a b&c HTTP/1.1\r\n\r\n"));
        QTest::keyClick(editor, Qt::Key_B, Qt::ControlModifier);
        QCOMPARE(editor->bytes(), QByteArray("GET /?q=YSBiJmM= HTTP/1.1\r\n\r\n"));
        editor->undo();
        QCOMPARE(editor->bytes(), QByteArray("GET /?q=a b&c HTTP/1.1\r\n\r\n"));
    }

    void theTargetCanBeWrittenAsAnAddress_data()
    {
        QTest::addColumn<QString>("text");
        QTest::addColumn<QString>("url");
        QTest::newRow("address") << u"https://a.test:8443/path"_s << u"https://a.test:8443"_s;
        QTest::newRow("plain") << u"http://a.test"_s << u"http://a.test"_s;
        QTest::newRow("six") << u"http://[::1]:81/"_s << u"http://[::1]:81"_s;
    }

    void theTargetCanBeWrittenAsAnAddress()
    {
        QFETCH(QString, text);
        QFETCH(QString, url);
        TargetDialog dialog({});
        dialog.setHostText(text);
        QCOMPARE(dialog.target().url(), url);
        dialog.setHostText({});
        QVERIFY(!dialog.isComplete());
        dialog.setHostText(u"example.com:8443"_s);
        QVERIFY(dialog.isComplete());
        QCOMPARE(dialog.target().port, 8443);
        QCOMPARE(dialog.target().host, u"example.com"_s);
        dialog.setHostText(u"example.com:port"_s);
        QVERIFY(!dialog.isComplete());
        dialog.setHostText(u"::1"_s);
        QVERIFY(dialog.isComplete());
    }

    // Scope

    void aHostIsAddedToTheScope()
    {
        m_core->addSamples(20);
        QTRY_COMPARE(m_core->count(), 20);
        history()->addToScope(m_core->page(3, 1).first(), true);
        QCOMPARE(m_core->scope(), QList<ScopeRule>({{true, true, u"https://auth.example.test/"_s, false}}));
        button(history(), u"inScope"_s)->click();
        QTRY_COMPARE(m_core->count(), 2);
        history()->addToScope(m_core->page(0, 1).first(), false);
        QTRY_COMPARE(m_core->count(), 0);
        QVERIFY(scope()->rules().size() == 2);
    }

    void rulesAreEdited()
    {
        m_window->showTab(MainWindow::Target);
        scope()->add({true, true, u"*.example.test"_s, false});
        QCOMPARE(m_core->scope().size(), 1);
        scope()->add({true, false, u"("_s, true});
        QVERIFY(scope()->problemText().contains(u"character 1"_s));
        scope()->remove(1);
        QVERIFY(scope()->problemText().isEmpty());
        QCOMPARE(m_core->scope(), QList<ScopeRule>({{true, true, u"*.example.test"_s, false}}));
    }

    // WebSockets

    void messagesOfWebSocketsAreShown()
    {
        m_window->showProxyTab(MainWindow::WebSocketsHistory);
        auto *page = m_window->findChild<WebSocketsPage *>();
        QCOMPARE(page->countText(), u"0"_s);
        m_origin->answer = "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\r\n\x81\x07{\"a\":1}\x82\x03one";
        const auto client = visit("/chat");
        QTRY_COMPARE(page->countText(), u"2"_s);
        const QAbstractItemModel *model = page->findChild<QTableView *>()->model();
        const auto cell = [&](int row, int column) { return model->index(row, column).data().toString(); };
        QVERIFY(cell(0, 1).endsWith(u"/chat"_s));
        QCOMPARE(cell(0, 2), u"← To client"_s);
        QCOMPARE(cell(1, 3), u"Binary"_s);
        page->findChild<QTableView *>()->selectRow(0);
        QTRY_COMPARE(editor(page)->bytes(), "{\n  \"a\": 1\n}");
        page->findChild<QLineEdit *>(u"filter"_s)->setText(u"ONE"_s);
        QTRY_COMPARE(page->countText(), u"1"_s);
        QCOMPARE(cell(0, 3), u"Binary"_s);
        m_core->newProject();
        QTRY_COMPARE(page->countText(), u"0"_s);
    }

    void messagesOfWebSocketsFollowTheScope()
    {
        m_window->showProxyTab(MainWindow::WebSocketsHistory);
        auto *page = m_window->findChild<WebSocketsPage *>();
        m_origin->answer = "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\r\n\x82\x03one";
        const auto one = visit("/one");
        QTRY_COMPARE(page->countText(), u"1"_s);
        const auto two = visit("/two");
        QTRY_COMPARE(page->countText(), u"2"_s);
        const QString origin = u"http://127.0.0.1:%1"_s.arg(m_origin->serverPort());
        const QAbstractItemModel *model = page->findChild<QTableView *>()->model();
        m_core->setScope({{true, true, origin + u"/one"_s, false}});
        button(page, u"inScope"_s)->click();
        QTRY_COMPARE(page->countText(), u"1"_s);
        QTRY_VERIFY(model->index(0, 1).data().toString().endsWith(u"/one"_s));
        // As many as before, but another one.
        m_core->setScope({{true, true, origin + u"/two"_s, false}});
        QTRY_VERIFY(model->index(0, 1).data().toString().endsWith(u"/two"_s));
        QCOMPARE(page->countText(), u"1"_s);
    }

    // Site map

    void theSiteMapGrows()
    {
        m_window->showTab(MainWindow::Target);
        m_core->addSamples(20);
        QAbstractItemModel *model = tree()->model();
        QTRY_COMPARE(model->rowCount(), 4);
        const QModelIndex shop = model->index(3, 0);
        QCOMPARE(shop.data().toString(), u"https://shop.example.test"_s);
        tree()->expand(shop);
        QCOMPARE(texts(shop), QStringList({u"account"_s, u"api"_s, u"assets"_s, u"robots.txt"_s}));
        // Choosing a place shows what was asked for there.
        tree()->setCurrentIndex(model->index(1, 0, shop));
        QTRY_COMPARE(siteMap()->countText(), u"12 of 20"_s);
        QCOMPARE(history()->countText(), u"20"_s);
        siteMap()->findChild<QTableView *>()->selectRow(0);
        QTRY_VERIFY(siteMap()->findChild<MessagePane *>(u"requestPane"_s)->editor()->bytes().startsWith("GET /api/v1/session"));

        // What is new is put where it belongs, and everything else stays as it is.
        const auto client = visit("/new/one");
        QTRY_COMPARE(model->rowCount(), 5);
        QVERIFY(tree()->isExpanded(model->index(4, 0)));
        QCOMPARE(tree()->currentIndex().data().toString(), u"api"_s);
        button(m_window.get(), u"everything"_s)->click();
        QTRY_COMPARE(siteMap()->countText(), u"21"_s);
    }

    void theSiteMapShowsTheScope()
    {
        m_window->showTab(MainWindow::Target);
        m_core->addSamples(20);
        QAbstractItemModel *model = tree()->model();
        QTRY_COMPARE(model->rowCount(), 4);
        const QModelIndex shop = model->index(3, 0);
        tree()->expand(shop);
        tree()->expand(model->index(1, 0, shop));
        tree()->setCurrentIndex(model->index(0, 0, model->index(1, 0, shop)));
        button(m_window.get(), u"treeInScope"_s)->click();
        QCOMPARE(model->rowCount(), 4);
        m_core->addToScope(u"https://shop.example.test/api"_s, true);
        QTRY_COMPARE(model->rowCount(), 1);
        QCOMPARE(texts(model->index(0, 0)), QStringList({u"api"_s}));
        QVERIFY(tree()->isExpanded(model->index(0, 0, model->index(0, 0))));
        QCOMPARE(tree()->currentIndex().data().toString(), u"v1"_s);
        m_core->newProject();
        QTRY_COMPARE(model->rowCount(), 0);
        QTRY_COMPARE(siteMap()->countText(), u"0"_s);
    }

    // What people lose is what they remember.

    void hexShowsWhatIsSent()
    {
        turnOn();
        const auto first = visit("/first"), second = visit("/second");
        QTRY_COMPARE(m_core->held().size(), 2);
        auto *pane = intercept()->findChild<MessagePane *>();
        const QByteArray before = pane->bytes();
        pane->setView(MessagePane::Hex);
        QTest::mouseClick(button(intercept(), u"forward"_s), Qt::LeftButton);
        QVERIFY(pane->bytes() != before);
        QTest::mouseClick(button(intercept(), u"forward"_s), Qt::LeftButton);
        QTRY_COMPARE(m_origin->received.size(), 2);
        QVERIFY(m_origin->received[0].left(12) != m_origin->received[1].left(12));
    }

    void changesAreNotLostWhenAllGo_data()
    {
        QTest::addColumn<bool>("turnOff");
        QTest::newRow("forward all") << false;
        QTest::newRow("turn off") << true;
    }

    void changesAreNotLostWhenAllGo()
    {
        QFETCH(const bool, turnOff);
        turnOn();
        const auto first = visit("/first");
        QTRY_COMPARE(m_core->held().size(), 1);
        const auto second = visit("/second");
        QTRY_COMPARE(m_core->held().size(), 2);
        const auto type = [&] {
            editor(intercept())->send(SCI_SETSEL, 5, 5);
            editor(intercept())->send(SCI_REPLACESEL, 0, sptr_t("changed-"));
        };
        QTRY_VERIFY(editor(intercept())->bytes().startsWith("GET /first"));
        type();
        // The other one is not shown when it goes.
        intercept()->findChild<QTableWidget *>()->selectRow(1);
        QVERIFY(editor(intercept())->bytes().startsWith("GET /second"));
        type();
        intercept()->findChild<QTableWidget *>()->selectRow(0);
        if (turnOff)
            QTest::keyClick(m_window.get(), Qt::Key_T, Qt::ControlModifier);
        else
            named(intercept(), u"Forward all"_s)->click();
        QTRY_COMPARE(m_origin->received.size(), 2);
        for (const QByteArray &received : std::as_const(m_origin->received))
            QVERIFY2(received.startsWith("GET /changed-"), received);
    }

    void whatIsTypedStaysWhenGoingBackAndForth()
    {
        RepeaterTab *tab = newTab("GET /one HTTP/1.1\r\n\r\n");
        MessageEditor *request = tab->requestPane()->editor();
        const auto type = [&](const char *text) {
            request->send(SCI_SELECTALL);
            request->send(SCI_REPLACESEL, 0, sptr_t(text));
        };
        const auto go = [&](const QString &name) { QTest::mouseClick(button(tab, name), Qt::LeftButton); };
        sendAndWait(tab, 1);
        type("GET /two HTTP/1.1\r\n\r\n");
        go(u"send"_s);
        // The next one is written while the answer is still on its way.
        type("GET /three HTTP/1.1\r\n\r\n");
        QTRY_COMPARE(tab->entryCount(), 2);
        QCOMPARE(request->bytes(), "GET /three HTTP/1.1\r\n\r\n");
        go(u"back"_s);
        QTRY_VERIFY(request->bytes().startsWith("GET /one"));
        go(u"forth"_s);
        QTRY_VERIFY(request->bytes().startsWith("GET /two"));
        go(u"forth"_s);
        QTRY_VERIFY(request->bytes().startsWith("GET /three"));
        type("GET /four HTTP/1.1\r\n\r\n");
        go(u"back"_s);
        QTRY_VERIFY(request->bytes().startsWith("GET /two"));
        go(u"forth"_s);
        QTRY_VERIFY(request->bytes().startsWith("GET /four"));
    }

    void anAnswerStandsBesideItsRequest()
    {
        RepeaterTab *tab = newTab("GET /one HTTP/1.1\r\n\r\n");
        sendAndWait(tab, 1);
        tab->requestPane()->editor()->send(SCI_SELECTALL);
        tab->requestPane()->editor()->send(SCI_REPLACESEL, 0, sptr_t("GET /two HTTP/1.1\r\n\r\n"));
        sendAndWait(tab, 2);
        const QByteArray answer = std::exchange(m_origin->answer, {});
        QTest::mouseClick(button(tab, u"send"_s), Qt::LeftButton);
        QTRY_COMPARE(m_origin->received.size(), 3);
        QTest::mouseClick(button(tab, u"back"_s), Qt::LeftButton);
        QTRY_VERIFY(tab->requestPane()->editor()->bytes().startsWith("GET /one"));
        tab->cancel();
        QCOMPARE(tab->statusText(), u"Cancelled"_s);
        m_origin->answer = answer;
    }

    void aDialogOutlivesItsProject()
    {
        RepeaterTab *tab = newTab("GET / HTTP/1.1\r\n\r\n");
        const QPointer<RepeaterTab> kept(tab);
        tab->setTarget({});
        QTimer::singleShot(0, this, [&] { m_core->newProject(); });
        // It asks where to, and another project comes meanwhile.
        QTest::mouseClick(button(tab, u"send"_s), Qt::LeftButton);
        QTRY_VERIFY(kept.isNull());
        QVERIFY(!QApplication::activeModalWidget());

        scope()->add({true, true, u"a.test"_s, false});
        QTimer::singleShot(0, this, [&] { m_core->newProject(); });
        emit scope()->findChild<RuleList *>()->editWanted(0);
        QVERIFY(scope()->rules().isEmpty());
    }

    void theSiteMapOpensTheBrowserToo()
    {
        QSignalSpy wanted(siteMap(), &HistoryPage::browserWanted);
        AppSettings settings = AppSettings::load();
        settings.browser = u"/nowhere"_s;
        m_window->applySettings(settings);
        button(siteMap(), u"emptyAction"_s)->click();
        QCOMPARE(wanted.size(), 1);
        QVERIFY(!m_window->banners()->texts().isEmpty());
    }

    // Decoder

    void decodingStepByStep()
    {
        auto *page = m_window->findChild<DecoderPage *>();
        emit handover()->toDecoder("eyJhIjoiJTQxIn0%3D");
        QVERIFY(m_window->tabTexts().contains(u"Decoder •"_s));
        m_window->showTab(MainWindow::Decoder);
        button(page, u"guess"_s)->click();
        const auto texts = [&] {
            QByteArrayList texts;
            for (const DecoderBlock *block : page->blocks())
                texts << block->bytes();
            return texts;
        };
        QCOMPARE(texts(), QByteArrayList({"eyJhIjoiJTQxIn0%3D", "eyJhIjoiJTQxIn0=", "{\"a\":\"%41\"}", "{\"a\":\"A\"}"}));

        // What is typed goes through all steps.
        page->setInput("abc");
        QCOMPARE(page->blocks().size(), 1);
        page->add(0, {DecoderStep::Encode, Codec::Hex, {}});
        page->add(1, {DecoderStep::Hash, Codec::Url, u"MD5"_s});
        MessageEditor *first = page->blocks().first()->editor();
        first->send(SCI_SETSEL, 0, 3);
        first->send(SCI_REPLACESEL, 0, sptr_t("\x7f!"));
        QCOMPARE(texts().mid(0, 2), QByteArrayList({"\x7f!", "7f21"}));
        QCOMPARE(texts().at(2).size(), 32);
        page->add(0, {DecoderStep::Decode, Codec::Hex, {}});
        QCOMPARE(page->blocks().size(), 2);
        QVERIFY(page->blocks().last()->problemText().startsWith(u"This is not hex"_s));
        page->setInput("plain");
        button(page, u"guess"_s)->click();
        QCOMPARE(page->blocks().size(), 1);
        QVERIFY(!page->blocks().first()->problemText().isEmpty());
    }

    void bytesThatAreNoTextStayAsTheyAre()
    {
        DecoderPage page;
        QByteArray all;
        for (int i = 0; i < 256; ++i)
            all.append(char(i));
        page.setInput(all);
        for (const Codec codec : {Codec::UrlAll, Codec::Base64, Codec::Hex, Codec::Gzip}) {
            page.add(0, {DecoderStep::Encode, codec, {}});
            page.add(1, {DecoderStep::Decode, codec, {}});
            QCOMPARE(page.blocks().last()->bytes(), all);
        }
    }

    // Comparer

    void twoMessagesAreCompared()
    {
        m_core->addSamples(20);
        QTRY_COMPARE(m_core->count(), 20);
        auto *page = m_window->findChild<ComparerPage *>();
        history()->sendToComparer(3, true);
        QTRY_COMPARE(page->count(), 1);
        history()->sendToComparer(5, true);
        QTRY_COMPARE(page->count(), 2);
        QVERIFY(m_window->tabTexts().contains(u"Comparer •"_s));
        m_window->showTab(MainWindow::Comparer);
        CompareWindow *window = page->compare(true);
        QTRY_VERIFY(window->statusText().endsWith(u"differences"_s));
        // The first one is the status.
        QCOMPARE(window->left()->selection() + window->right()->selection(), "401200");
        window->go(true);
        QVERIFY(window->left()->selection() != "401");
        window->close();
        emit handover()->toComparer("same");
        emit handover()->toComparer("same");
        CompareWindow *same = page->compare(false);
        QTRY_COMPARE(same->statusText(), u"They are the same"_s);
        page->findChild<QTableWidget *>(u"second"_s)->selectRow(0);
        button(page, u"remove"_s)->click();
        QCOMPARE(page->count(), 3);
    }

    void bothSidesScrollTogether()
    {
        QByteArray left = "start\n", right = "start\n";
        for (int i = 0; i < 300; ++i) {
            const QByteArray line = "line " + QByteArray::number(i) + '\n';
            left += line;
            right += i < 100 ? "more\n" + line : line;
        }
        CompareWindow window(m_core.get(), {u"a"_s, left}, {u"b"_s, right}, true, nullptr);
        window.show();
        QTRY_VERIFY(window.statusText().endsWith(u"differences"_s));
        window.left()->send(SCI_SETFIRSTVISIBLELINE, 201);
        QTRY_COMPARE(window.right()->send(SCI_GETFIRSTVISIBLELINE), 301);
        window.right()->send(SCI_SETFIRSTVISIBLELINE, 251);
        QTRY_COMPARE(window.left()->send(SCI_GETFIRSTVISIBLELINE), 151);
    }

    // Match and replace

    void messagesAreChangedByRules()
    {
        m_window->showProxyTab(MainWindow::MatchAndReplace);
        replace()->add({true, false, ReplaceRule::Header, {}, u"X-Added: 1"_s, false, {}});
        replace()->add({true, false, ReplaceRule::FirstLine, u"/old"_s, u"/new"_s, false, {}});
        const auto client = visit("/old");
        QTRY_COMPARE(m_origin->received.size(), 1);
        QVERIFY(m_origin->received.first().startsWith("GET /new HTTP/1.1\r\n"));
        QVERIFY(m_origin->received.first().contains("\r\nX-Added: 1\r\n"));
    }

    void replaceRulesAreEdited()
    {
        m_window->showProxyTab(MainWindow::MatchAndReplace);
        const ReplaceRule first{true, true, ReplaceRule::Body, u"a"_s, u"b"_s, false, u"first"_s};
        const ReplaceRule second{true, false, ReplaceRule::Header, u"("_s, u"b"_s, true, u"second"_s};
        replace()->add(first);
        replace()->add(second);
        QVERIFY(replace()->problemText().startsWith(u"Rule 2 does nothing"_s));
        auto *list = replace()->findChild<RuleList *>();
        auto *table = replace()->findChild<QTableWidget *>();
        list->setCurrent(1);
        named(list, u"Up"_s)->click();
        QCOMPARE(m_core->replaceRules(), QList<ReplaceRule>({second, first}));
        QCOMPARE(table->currentRow(), 0);
        table->item(0, 0)->setCheckState(Qt::Unchecked);
        QVERIFY(!m_core->replaceRules().first().enabled && replace()->problemText().isEmpty());
        named(list, u"Remove"_s)->click();
        replace()->findChild<QCheckBox *>()->click();
        bool inScope = false;
        QCOMPARE(m_core->replaceRules(&inScope), QList<ReplaceRule>({first}));
        QVERIFY(inScope);
        QTimer::singleShot(0, this, [&] {
            auto *dialog = qobject_cast<QDialog *>(QApplication::activeModalWidget());
            dialog->findChild<QLineEdit *>(u"with"_s)->setText(u"X: y"_s);
            dialog->accept();
        });
        button(list, u"add"_s)->click();
        QCOMPARE(m_core->replaceRules().last(), (ReplaceRule{true, false, ReplaceRule::Header, {}, u"X: y"_s, false, {}}));
        // They belong to the project.
        m_core->newProject();
        QTRY_VERIFY(replace()->rules().isEmpty());
    }

    // For people to look at: PICTURES=<folder> tst_tools pictures
    void pictures()
    {
        const QString folder = qEnvironmentVariable("PICTURES");
        if (folder.isEmpty())
            QSKIP("no folder for them");
        for (const auto &[theme, name] : {std::pair(Theme::Graphite, u"graphite"_s), std::pair(Theme::Paper, u"paper"_s)}) {
            applyTheme(*qApp, theme);
            const auto shoot = [&](const QString &what) {
                QTest::qWait(150);
                m_window->grab().save(folder + u'/' + what + u'-' + name + u".png"_s);
            };
            m_window->showProxyTab(MainWindow::Intercept);
            m_window->showTab(MainWindow::Proxy);
            shoot(u"intercept-off"_s);
            InterceptRules rules;
            rules.enabled = true;
            m_core->setIntercept(rules);
            const auto one = visit("/api/v1/cart?item=118"), two = visit("/login");
            QTRY_COMPARE(m_core->held().size(), 2);
            shoot(u"intercept"_s);
            m_core->setIntercept({});
            m_window->showTab(MainWindow::Repeater);
            RepeaterTab *tab = newTab("POST /api/v1/checkout HTTP/1.1\r\nHost: shop.example.test\r\nContent-Type: application/json\r\n\r\n{\"total\": 1}");
            sendAndWait(tab, 1);
            shoot(u"repeater"_s);
            m_window->showTab(MainWindow::Target);
            if (theme == Theme::Graphite)
                m_core->addSamples(200);
            QTRY_VERIFY(tree()->model()->rowCount() >= 4);
            const QModelIndex shop = tree()->model()->index(tree()->model()->rowCount() - 1, 0);
            tree()->expand(shop);
            tree()->expand(tree()->model()->index(1, 0, shop));
            tree()->setCurrentIndex(tree()->model()->index(1, 0, shop));
            QTest::qWait(300);
            siteMap()->findChild<QTableView *>()->selectRow(1);
            shoot(u"site-map"_s);
            auto *target = m_window->findChild<QTabWidget *>(u"target"_s);
            const auto back = qScopeGuard([&] { target->setCurrentIndex(0); });
            target->setCurrentIndex(1);
            scope()->add({true, true, u"https://shop.example.test/"_s, false});
            scope()->add({true, false, u"https://shop.example.test/logout"_s, false});
            shoot(u"scope"_s);
            m_core->setScope({});
            m_window->showProxyTab(MainWindow::MatchAndReplace);
            m_core->setReplaceRules({}, false);
            replace()->add({true, false, ReplaceRule::Header, u"^User-Agent: .*$"_s, u"User-Agent: Mozilla/5.0 (iPhone)"_s, true, u"Look like a phone"_s});
            replace()->add({true, false, ReplaceRule::Header, {}, u"X-Forwarded-For: 127.0.0.1"_s, false, {}});
            replace()->add({false, true, ReplaceRule::Header, u"^Content-Security-Policy:.*$"_s, {}, true, u"Allow scripts"_s});
            shoot(u"replace"_s);
            m_window->showProxyTab(MainWindow::WebSocketsHistory);
            const QByteArray before = std::exchange(m_origin->answer, "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\r\n"
                                                                      "\x81\x1b{\"type\":\"price\",\"value\":14}\x81\x05hello\x89\x02hi");
            const auto chat = visit("/live/prices");
            QTest::qWait(200);
            m_window->findChild<WebSocketsPage *>()->findChild<QTableView *>()->selectRow(0);
            shoot(u"websockets"_s);
            m_origin->answer = before;
            m_window->showTab(MainWindow::Decoder);
            auto *decoder = m_window->findChild<DecoderPage *>();
            decoder->setInput("eyJ1c2VyIjoiYWRhIiwicm9sZSI6InVzZXIifQ%3D%3D");
            decoder->guess(0);
            shoot(u"decoder"_s);
            m_window->showTab(MainWindow::Comparer);
            history()->sendToComparer(5, true);
            history()->sendToComparer(7, true);
            QTest::qWait(200);
            shoot(u"comparer"_s);
            CompareWindow *compared = m_window->findChild<ComparerPage *>()->compare(true);
            QTRY_VERIFY(compared->statusText().endsWith(u"differences"_s));
            QTest::qWait(100);
            compared->grab().save(folder + u"/compare-"_s + name + u".png"_s);
            compared->close();
        }
        applyTheme(*qApp, Theme::Graphite);
    }

private:
    InterceptPage *intercept() const { return m_window->findChild<InterceptPage *>(); }
    HistoryPage *history() const { return m_window->findChild<HistoryPage *>(u"history"_s); }
    RepeaterPage *repeater() const { return m_window->findChild<RepeaterPage *>(); }
    ScopePage *scope() const { return m_window->findChild<ScopePage *>(); }
    HistoryPage *siteMap() const { return m_window->findChild<HistoryPage *>(u"siteMap"_s); }
    QTreeView *tree() const { return m_window->findChild<QTreeView *>(); }
    static QStringList texts(const QModelIndex &above)
    {
        QStringList texts;
        for (int row = 0; row < above.model()->rowCount(above); ++row)
            texts << above.model()->index(row, 0, above).data().toString();
        return texts;
    }
    ReplacePage *replace() const { return m_window->findChild<ReplacePage *>(); }
    static QPushButton *named(const QWidget *where, const QString &text)
    {
        for (QPushButton *button : where->findChildren<QPushButton *>()) {
            if (button->text() == text)
                return button;
        }
        return nullptr;
    }
    static QPushButton *button(const QWidget *where, const QString &name) { return where->findChild<QPushButton *>(name); }
    static MessageEditor *editor(const QWidget *where) { return where->findChild<MessagePane *>()->editor(); }

    void turnOn()
    {
        m_window->showProxyTab(MainWindow::Intercept);
        InterceptRules rules = m_core->intercept();
        rules.enabled = true;
        m_core->setIntercept(rules);
    }

    std::unique_ptr<QTcpSocket> visit(const QByteArray &path)
    {
        auto client = std::make_unique<QTcpSocket>();
        client->connectToHost(QHostAddress(QHostAddress::LocalHost), m_core->listeners().first().port);
        const QByteArray host = "127.0.0.1:" + QByteArray::number(m_origin->serverPort());
        client->write("GET http://" + host + path + " HTTP/1.1\r\nHost: " + host + "\r\n\r\n");
        return client;
    }

    RepeaterTab *newTab(const QByteArray &request)
    {
        m_window->showTab(MainWindow::Repeater);
        RepeaterRequest tab;
        tab.target = {u"127.0.0.1"_s, m_origin->serverPort(), false, false, {}};
        tab.request = request;
        m_core->addRepeaterTab(tab);
        return repeater()->tabs().last();
    }

    void sendAndWait(RepeaterTab *tab, int count)
    {
        QTest::mouseClick(button(tab, u"send"_s), Qt::LeftButton);
        QTRY_COMPARE(tab->entryCount(), count);
    }

    QTemporaryDir m_settings;
    std::unique_ptr<QTemporaryDir> m_folder;
    std::unique_ptr<Origin> m_origin;
    std::unique_ptr<CoreClient> m_core;
    std::unique_ptr<MainWindow> m_window;
};

QTEST_MAIN(tst_tools)
#include "tst_tools.moc"

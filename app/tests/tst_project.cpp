#include "AppSettings.h"
#include "BannerBar.h"
#include "CoreClient.h"
#include "HistoryPage.h"
#include "MainWindow.h"
#include "SettingsDialog.h"
#include "Tokens.h"

#include <QFileDialog>
#include <QLabel>
#include <QMenuBar>
#include <QMessageBox>
#include <QPlainTextEdit>
#include <QPushButton>
#include <QSettings>
#include <QSpinBox>
#include <QStatusBar>
#include <QTableView>
#include <QTcpServer>
#include <QTemporaryDir>
#include <QComboBox>
#include <QDialogButtonBox>
#include <QLineEdit>
#include <QCheckBox>
#include <QClipboard>
#include <QMenu>
#include <QTcpSocket>
#include <QTimer>
#include <QtTest>

using namespace Qt::StringLiterals;

class tst_project : public QObject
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
        m_asked.clear();
        open();
    }

    void cleanup()
    {
        m_window.reset();
        m_core.reset();
    }

    void projectComesBack()
    {
        fill(20);
        const QString path = m_folder->filePath(u"Dự án.spx"_s);
        m_picked = path;
        trigger(u"Save as"_s);
        QTRY_VERIFY(m_window->windowTitle().startsWith(u"Dự án"_s));
        QTRY_VERIFY(m_window->banners()->texts().join(u' ').contains(u"cookies and tokens"_s));
        QVERIFY(m_window->close());

        open();
        QVERIFY(!m_window->windowTitle().contains(u"Dự án"_s));
        trigger(u"Open project"_s);
        QTRY_COMPARE(m_core->count(), 20);
        QCOMPARE(m_window->findChild<HistoryPage *>(u"history"_s)->findChild<QTableView *>()->model()->index(12, 3).data().toString(), u"/api/v1/checkout"_s);
        QVERIFY(m_window->windowTitle().startsWith(u"Dự án"_s));
        QCOMPARE(AppSettings::load().recentProjects, QStringList{path});
        // The reminder comes once.
        m_picked = m_folder->filePath(u"other.spx"_s);
        trigger(u"Save as"_s);
        QTRY_VERIFY(m_window->windowTitle().startsWith(u"other"_s));
        QVERIFY(m_window->banners()->texts().isEmpty());
    }

    void closingATemporaryProjectAsks()
    {
        QVERIFY(!asksOnClose()); // There is nothing to lose yet.
        open();
        fill(3);
        answer(u"Cancel"_s);
        QVERIFY(!m_window->close());
        QCOMPARE(m_asked.size(), 1);
        QVERIFY(m_window->isVisible());

        m_picked = m_folder->filePath(u"kept.spx"_s);
        answer(u"Save"_s);
        m_window->close();
        QTRY_VERIFY(!m_window->isVisible());
        QVERIFY(QFile::exists(m_picked));

        open();
        fill(3);
        answer(u"Discard"_s);
        QVERIFY(m_window->close());
        QCOMPARE(m_asked.size(), 3);
    }

    void anotherProjectAsksAsWell()
    {
        fill(3);
        answer(u"Cancel"_s);
        trigger(u"New project"_s);
        QCOMPARE(m_core->count(), 3);
        answer(u"Discard"_s);
        trigger(u"New project"_s);
        QTRY_COMPARE(m_core->count(), 0);
    }

    void aProjectThatCannotBeOpenedIsTold()
    {
        m_picked = m_folder->filePath(u"notes.spx"_s);
        QFile file(m_picked);
        QVERIFY(file.open(QIODevice::WriteOnly));
        file.write("hello");
        file.close();
        trigger(u"Open project"_s);
        QTRY_VERIFY(m_window->banners()->texts().join(u' ').contains(u"not a SemiProxy project"_s));
    }

    void leftoverIsOfferedOnce()
    {
        fill(5);
        const QString path = m_folder->filePath(u"temporary/temporary-1-1.spx"_s);
        m_core->saveAs(path);
        QTRY_VERIFY(!m_core->isTemporary());
        m_window.reset();
        m_core.reset();

        open();
        QVERIFY(m_window->banners()->texts().join(u' ').contains(u"not saved"_s));
        m_window->banners()->press(u"Recover"_s);
        QTRY_COMPARE(m_core->count(), 5);
        QVERIFY(m_core->isTemporary());
        QVERIFY(m_window->banners()->texts().isEmpty());
        answer(u"Discard"_s);
        m_window->close();
        m_window.reset();
        m_core.reset();
        open();
        QVERIFY(m_window->banners()->texts().isEmpty());
    }

    void busyPortShowsABanner()
    {
        QTcpServer other;
        QVERIFY(other.listen(QHostAddress::LocalHost));
        AppSettings settings = AppSettings::load();
        settings.listeners = {u"127.0.0.1:%1"_s.arg(other.serverPort())};
        settings.save();
        open();
        QTRY_VERIFY(m_window->banners()->texts().join(u' ').contains(u"Port %1 is already in use"_s.arg(other.serverPort())));
        QVERIFY(m_window->banners()->buttons().contains(u"Change port"_s));
        QTRY_VERIFY(statusText().contains(u"not listening"_s));

        other.close();
        m_window->applySettings(settings);
        QTRY_VERIFY(m_window->banners()->texts().isEmpty());
        QTRY_VERIFY(statusText().contains(QString::number(settings.listeners.first().section(u':', -1).toInt())));
    }

    void storeProblemStaysVisible()
    {
        emit m_core->storeProblem(u"disk full"_s);
        QVERIFY(m_window->banners()->texts().join(u' ').contains(u"disk full"_s));
        QVERIFY(m_window->banners()->texts().join(u' ').contains(u"not being saved"_s));
        QVERIFY(!m_window->banners()->buttons().contains(u"Dismiss"_s));
    }

    void aDiskThatWorksAgainIsTold()
    {
        emit m_core->storeProblem(u"disk full"_s);
        emit m_core->storeSolved();
        QCOMPARE(m_window->banners()->texts().size(), 1);
        QVERIFY(m_window->banners()->texts().first().contains(u"saved again"_s));
        QVERIFY(m_window->banners()->buttons().contains(u"Dismiss"_s));
    }

    void deletingLeftoversAsks()
    {
        fill(5);
        const QString path = m_folder->filePath(u"temporary/temporary-1-1.spx"_s);
        m_core->saveAs(path);
        QTRY_VERIFY(!m_core->isTemporary());
        open();
        answer(u"Cancel"_s);
        m_window->banners()->press(u"Delete"_s);
        QCOMPARE(m_asked.size(), 1);
        QVERIFY(QFile::exists(path));
        QVERIFY(!m_window->banners()->texts().isEmpty());
        answer(u"Delete"_s);
        m_window->banners()->press(u"Delete"_s);
        QTRY_VERIFY(!QFile::exists(path));
        QVERIFY(m_window->banners()->texts().isEmpty());
    }

    // The dialog has to know the whole name, or it cannot ask before a file is replaced.
    void theSaveDialogAddsTheSuffixItself()
    {
        const std::unique_ptr<QFileDialog> dialog(m_window->makeFileDialog(true));
        QCOMPARE(dialog->defaultSuffix(), u"spx"_s);
        QVERIFY(dialog->nameFilters().first().contains(u"*.spx"_s));
        // Projects from before.
        QVERIFY(std::unique_ptr<QFileDialog>(m_window->makeFileDialog(false))->nameFilters().first().contains(u"*.semi"_s));
        QCOMPARE(dialog->acceptMode(), QFileDialog::AcceptSave);
        QVERIFY(!dialog->testOption(QFileDialog::DontConfirmOverwrite));
    }

    void aMissingBrowserIsTold()
    {
        AppSettings settings = AppSettings::load();
        settings.browser = m_folder->filePath(u"missing"_s);
        m_window->applySettings(settings);
        QTRY_VERIFY(statusText().contains(u"127.0.0.1"_s));
        m_window->openBrowser();
        QVERIFY(m_window->banners()->texts().join(u' ').contains(u"did not start"_s));
        m_window->banners()->press(u"Dismiss"_s);
        QVERIFY(m_window->banners()->texts().isEmpty());
    }

    void settingsComeBackAsTheyWere()
    {
        AppSettings settings;
        settings.listeners = {u"127.0.0.1:8081"_s, u"[::1]:9090"_s};
        settings.passthrough = {u"*.bank.example"_s, u"example.test"_s};
        settings.bodyLimitMb = 250;
        settings.http2 = false;
        settings.upstream = {true, true, u"proxy.test"_s, 1080, u"ada"_s, u"secret"_s, {u"localhost"_s, u"*.test"_s}};
        settings.browser = u"/usr/bin/chromium"_s;
        settings.ai = {true, 9876, u"0123456789abcdef"_s, true, false};
        SettingsDialog dialog(m_core.get(), settings);
        QCOMPARE(dialog.settings(), settings);
        dialog.settings().save();
        QCOMPARE(AppSettings::load(), settings);
        dialog.findChild<QComboBox *>(u"upstreamKind"_s)->setCurrentIndex(0);
        // Turned off, but not forgotten.
        QVERIFY(!dialog.settings().upstream.on && dialog.settings().upstream.password == u"secret"_s);
        dialog.findChild<QComboBox *>(u"upstreamKind"_s)->setCurrentIndex(1);
        dialog.findChild<QLineEdit *>(u"upstreamHost"_s)->clear();
        QVERIFY(!dialog.findChild<QDialogButtonBox *>()->button(QDialogButtonBox::Save)->isEnabled());
        dialog.findChild<QComboBox *>(u"upstreamKind"_s)->setCurrentIndex(0);
        QVERIFY(dialog.findChild<QDialogButtonBox *>()->button(QDialogButtonBox::Save)->isEnabled());
        QCOMPARE(AppSettings().listeners, QStringList{u"127.0.0.1:8080"_s});
        QCOMPARE(AppSettings().bodyLimitMb, 100);
    }

    void listeningOnAllAddressesAsks()
    {
        AppSettings settings = AppSettings::load();
        settings.listeners = {u"0.0.0.0:8080"_s};
        SettingsDialog dialog(m_core.get(), settings);
        dialog.show();
        answer(u"Cancel"_s);
        dialog.accept();
        QVERIFY(dialog.isVisible());
        QVERIFY(m_asked.last().contains(u"other computers"_s));
        answer(u"Listen anyway"_s);
        dialog.accept();
        QVERIFY(!dialog.isVisible());
        QCOMPARE(dialog.result(), int(QDialog::Accepted));
    }

    void exportWritesTheAuthority()
    {
        for (const auto &[name, start] : {std::pair(u"ca.pem"_s, QByteArray("-----BEGIN CERTIFICATE")), std::pair(u"ca.der"_s, QByteArray("\x30\x82"))}) {
            const QString path = m_folder->filePath(u"out-"_s + name);
            QCOMPARE(m_core->exportCertificate(path), QString());
            QFile file(path);
            QVERIFY(file.open(QIODevice::ReadOnly));
            const QByteArray content = file.readAll();
            QVERIFY(content.startsWith(start) && !content.contains("PRIVATE"));
        }
        QVERIFY(!m_core->exportCertificate(m_folder->filePath(u"missing/ca.pem"_s)).isEmpty());
    }

    void rulesAloneAreWorthSaving()
    {
        m_core->setScope({{true, true, u"a.test"_s, false}});
        QStringList asked;
        QTimer::singleShot(0, this, [&] {
            auto *box = qobject_cast<QMessageBox *>(QApplication::activeModalWidget());
            asked << box->text();
            box->button(QMessageBox::Cancel)->click();
        });
        m_window->close();
        QCOMPARE(asked, QStringList{u"Save the project?"_s});
        QVERIFY(m_window->isVisible());
        m_core->setScope({});
    }

    void anAiCanBeLetIn()
    {
        AppSettings settings = AppSettings::load();
        QVERIFY(!settings.ai.on && settings.ai.token.isEmpty());
        SettingsDialog dialog(m_core.get(), settings);
        QVERIFY(!dialog.settings().ai.on && dialog.settings().ai.token.isEmpty());
        dialog.findChild<QCheckBox *>(u"ai"_s)->setChecked(true);
        const auto *where = dialog.findChild<QLabel *>(u"aiWhere"_s);
        const QList<QAction *> kinds = dialog.findChild<QPushButton *>(u"aiCopy"_s)->menu()->actions();
        QVERIFY(where->text().isEmpty());
        // VS Code says nothing about a file with this in another place.
        kinds[1]->trigger();
        QVERIFY(where->text().contains(u".mcp.json"_s) && where->text().contains(u"not in .vscode"_s));
        kinds[0]->trigger();
        QVERIFY(where->text().contains(u"terminal"_s));
        settings = dialog.settings();
        QVERIFY(settings.ai.on && settings.ai.token.size() >= 32 && !settings.ai.send && settings.ai.hideSecrets);
        QVERIFY(QApplication::clipboard()->text().contains(settings.ai.token));

        QTcpServer other;
        QVERIFY(other.listen(QHostAddress::LocalHost));
        settings.ai.port = other.serverPort();
        m_window->applySettings(settings);
        QVERIFY(m_window->banners()->texts().join(u' ').contains(u"AI programs have no access"_s));
        other.close();
        m_window->applySettings(settings);
        QVERIFY(m_window->banners()->texts().isEmpty());
        auto *status = m_window->findChild<QLabel *>(u"aiStatus"_s);
        QCOMPARE(status->text(), u"AI may read"_s);
        settings.ai.hideSecrets = false;
        m_window->applySettings(settings);
        QCOMPARE(status->text(), u"AI may read, and sees all secrets"_s);
        settings.ai.hideSecrets = true;
        m_window->applySettings(settings);

        QTcpSocket client;
        client.connectToHost(QHostAddress(QHostAddress::LocalHost), settings.ai.port);
        const QByteArray body = R"({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"search_history","arguments":{"text":"<b>login"}}})";
        client.write("POST /mcp HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer " + settings.ai.token.toLatin1() + "\r\nContent-Length: "
                     + QByteArray::number(body.size()) + "\r\n\r\n" + body);
        QTRY_COMPARE(status->text(), u"AI: search_history <b>login"_s);
        QVERIFY(status->toolTip().contains(u"&lt;b&gt;login"_s));
        settings.ai.on = false;
        m_window->applySettings(settings);
        QVERIFY(status->isHidden());
    }

    // For people to look at: PICTURES=<folder> tst_project pictures
    void pictures()
    {
        const QString folder = qEnvironmentVariable("PICTURES");
        if (folder.isEmpty())
            QSKIP("no folder for them");
        for (const auto &[theme, name] : {std::pair(Theme::Graphite, u"graphite"_s), std::pair(Theme::Paper, u"paper"_s)}) {
            applyTheme(*qApp, theme);
            AppSettings settings;
            settings.listeners = {u"127.0.0.1:8080"_s, u"0.0.0.0:8081"_s};
            settings.passthrough = {u"*.bank.example"_s};
            settings.upstream.on = true;
            settings.upstream.host = u"proxy.example.com"_s;
            SettingsDialog dialog(m_core.get(), settings);
            dialog.show();
            QVERIFY(dialog.grab().save(folder + u"/settings-"_s + name + u".png"_s));
            m_window->banners()->show(u"a"_s, u"Port 8080 is already in use."_s, {{u"Change port"_s, [] {}}});
            m_window->banners()->show(u"b"_s, u"New requests are not being saved to the project: disk full"_s, {}, false);
            QTest::qWait(100);
            QVERIFY(m_window->grab().save(folder + u"/banners-"_s + name + u".png"_s));
        }
        applyTheme(*qApp, Theme::Graphite);
    }

private:
    void open()
    {
        m_window.reset();
        m_core.reset();
        QString error;
        m_core = CoreClient::open(m_folder->path(), &error);
        QVERIFY2(m_core, qPrintable(error));
        m_window = std::make_unique<MainWindow>(m_core.get());
        m_window->setFilePicker([this](bool) { return m_picked; });
        m_window->start();
        m_window->show();
        QVERIFY(QTest::qWaitForWindowExposed(m_window.get()));
    }

    void fill(int rows)
    {
        m_core->addSamples(rows);
        QTRY_COMPARE(m_core->count(), rows);
    }

    bool asksOnClose()
    {
        m_window->close();
        return !m_asked.isEmpty();
    }

    void trigger(const QString &name)
    {
        for (const QAction *menu : m_window->menuBar()->actions()) {
            for (QAction *action : menu->menu()->actions()) {
                if (action->text().remove(u'&').startsWith(name))
                    return action->trigger();
            }
        }
        QFAIL(qPrintable(name));
    }

    // Presses this button in the next question.
    void answer(const QString &button)
    {
        auto *timer = new QTimer(this);
        connect(timer, &QTimer::timeout, this, [this, timer, button] {
            auto *box = qobject_cast<QMessageBox *>(QApplication::activeModalWidget());
            if (!box)
                return;
            timer->deleteLater();
            timer->stop();
            m_asked << box->text() + u' ' + box->informativeText();
            for (QAbstractButton *candidate : box->buttons()) {
                if (candidate->text().remove(u'&') == button)
                    return candidate->click();
            }
            box->reject();
        });
        timer->start(5);
    }

    QString statusText() const
    {
        QStringList texts;
        for (const QLabel *label : m_window->statusBar()->findChildren<QLabel *>())
            texts << label->text();
        return texts.join(u' ');
    }

    QTemporaryDir m_settings;
    std::unique_ptr<QTemporaryDir> m_folder;
    std::unique_ptr<CoreClient> m_core;
    std::unique_ptr<MainWindow> m_window;
    QString m_picked;
    QStringList m_asked;
};

QTEST_MAIN(tst_project)
#include "tst_project.moc"

#include "MainWindow.h"

#include "BannerBar.h"
#include "ComparerPage.h"
#include "CoreClient.h"
#include "DecoderPage.h"
#include "Handover.h"
#include "HistoryPage.h"
#include "InterceptPage.h"
#include "IntruderPage.h"
#include "RepeaterPage.h"
#include "ReplacePage.h"
#include "ScopePage.h"
#include "SettingsDialog.h"
#include "SiteMapPage.h"
#include "Tokens.h"
#include "WebSocketsPage.h"

#include <QActionGroup>
#include <QApplication>
#include <QCloseEvent>
#include <QDateTime>
#include <QFileDialog>
#include <QLabel>
#include <QLocale>
#include <QMenuBar>
#include <QMessageBox>
#include <QPushButton>
#include <QSettings>
#include <QShortcut>
#include <QStandardPaths>
#include <QStatusBar>
#include <QTabWidget>
#include <QTime>
#include <QVBoxLayout>

#include <algorithm>
#include <memory>
#include <utility>

using namespace Qt::StringLiterals;

static QWidget *notYet()
{
    auto *label = new QLabel(MainWindow::tr("Not available yet"));
    label->setAlignment(Qt::AlignCenter);
    label->setForegroundRole(QPalette::PlaceholderText);
    return label;
}

MainWindow::MainWindow(CoreClient *core, QWidget *parent)
    : QMainWindow(parent), m_core(core), m_settings(AppSettings::load()), m_tabs(new QTabWidget), m_proxyTabs(new QTabWidget),
      m_banners(new BannerBar), m_listening(new QLabel), m_project(new QLabel), m_ai(new QLabel)
{
    setWindowTitle(QApplication::applicationName());
    resize(1440, 860);
    m_pickFile = [this](bool save) {
        const std::unique_ptr<QFileDialog> dialog(makeFileDialog(save));
        return dialog->exec() == QDialog::Accepted ? dialog->selectedFiles().value(0) : QString();
    };
    m_project->setTextFormat(Qt::PlainText);

    m_proxyTabs->setDocumentMode(true);
    for (const QString &name : {tr("Intercept"), tr("HTTP history"), tr("WebSockets history"), tr("Match and replace")})
        m_proxyTabs->addTab(notYet(), name);
    m_proxyTabs->setCurrentIndex(HttpHistory);

    m_tabs->setDocumentMode(true);
    for (const QString &name : {tr("Target"), tr("Proxy"), tr("Intruder"), tr("Repeater"), tr("Decoder"), tr("Comparer")})
        m_tabs->addTab(name == tr("Proxy") ? m_proxyTabs : notYet(), name);
    m_tabs->setCurrentIndex(Proxy);
    auto *settings = new QPushButton(tr("Settings"));
    settings->setProperty("flat", true);
    settings->setEnabled(core);
    connect(settings, &QPushButton::clicked, this, &MainWindow::openSettings);
    m_tabs->setCornerWidget(settings);

    auto *center = new QWidget;
    auto *all = new QVBoxLayout(center);
    all->setContentsMargins(0, 0, 0, 0);
    all->setSpacing(0);
    all->addWidget(m_banners);
    all->addWidget(m_tabs, 1);
    setCentralWidget(center);
    statusBar()->setSizeGripEnabled(false);
    m_listening->setContentsMargins(10, 3, 10, 3);
    m_project->setContentsMargins(10, 3, 12, 3);
    statusBar()->addWidget(m_listening);
    m_ai->setObjectName(u"aiStatus"_s);
    m_ai->setTextFormat(Qt::PlainText);
    m_ai->setContentsMargins(10, 3, 10, 3);
    statusBar()->addWidget(m_ai);
    m_ai->hide();
    statusBar()->addPermanentWidget(m_project);

    if (core)
        connectCore();
    makeMenus();
    if (core)
        showProject();
}

QFileDialog *MainWindow::makeFileDialog(bool save)
{
    const QString folder = m_settings.recentProjects.isEmpty() ? QStandardPaths::writableLocation(QStandardPaths::DocumentsLocation)
                                                               : QFileInfo(m_settings.recentProjects.first()).path();
    auto *dialog = new QFileDialog(this, save ? tr("Save project as") : tr("Open project"), folder, tr("SemiProxy project (*.semi)"));
    dialog->setAcceptMode(save ? QFileDialog::AcceptSave : QFileDialog::AcceptOpen);
    dialog->setFileMode(save ? QFileDialog::AnyFile : QFileDialog::ExistingFile);
    // It has to know the whole name: otherwise it could not ask before a file is replaced.
    dialog->setDefaultSuffix(u"semi"_s);
    if (save)
        dialog->selectFile(u"project.semi"_s);
    return dialog;
}

void MainWindow::connectCore()
{
    m_history = new HistoryPage(m_core);
    setProxyPage(HttpHistory, m_history);
    connect(m_history, &HistoryPage::browserWanted, this, &MainWindow::openBrowser);
    m_intercept = new InterceptPage(m_core);
    setProxyPage(Intercept, m_intercept);
    connect(m_intercept, &InterceptPage::browserWanted, this, &MainWindow::openBrowser);
    connect(new QShortcut(Qt::CTRL | Qt::Key_T, this), &QShortcut::activated, m_intercept, &InterceptPage::toggle);
    connect(m_core, &CoreClient::heldChanged, this, [this] {
        const qsizetype held = m_core->held().size();
        m_proxyTabs->setTabText(Intercept, held ? tr("Intercept (%1)").arg(held) : tr("Intercept"));
    });
    setProxyPage(WebSocketsHistory, new WebSocketsPage(m_core));
    setProxyPage(MatchAndReplace, new ReplacePage(m_core));
    m_repeater = new RepeaterPage(m_core);
    setTabPage(Repeater, m_repeater);
    m_intruder = new IntruderPage(m_core);
    setTabPage(Intruder, m_intruder);
    connect(m_core, &CoreClient::repeaterTabAdded, this, [this] { markTab(Repeater, true); });
    connect(m_core, &CoreClient::intruderTabAdded, this, [this] { markTab(Intruder, true); });
    connect(m_tabs, &QTabWidget::currentChanged, this, [this](int tab) { markTab(Tab(tab), false); });
    m_decoder = new DecoderPage;
    setTabPage(Decoder, m_decoder);
    m_comparer = new ComparerPage(m_core);
    setTabPage(Comparer, m_comparer);
    connect(handover(), &Handover::toDecoder, this, [this](const QByteArray &bytes) {
        m_decoder->setInput(bytes);
        markTab(Decoder, true);
    });
    connect(handover(), &Handover::toComparer, this, [this](const QByteArray &bytes) {
        m_comparer->add(bytes);
        markTab(Comparer, true);
    });
    m_siteMap = new SiteMapPage(m_core);
    connect(m_siteMap->requests(), &HistoryPage::browserWanted, this, &MainWindow::openBrowser);
    auto *target = new QTabWidget;
    target->setObjectName(u"target"_s);
    target->setDocumentMode(true);
    target->addTab(m_siteMap, tr("Site map"));
    target->addTab(new ScopePage(m_core), tr("Scope"));
    setTabPage(Target, target);
    // Whoever lets an AI in wants to know what it does.
    connect(m_core, &CoreClient::aiCalled, this, [this](const QString &tool, const QString &detail, const QString &problem) {
        QString line = u"%1  %2 %3"_s.arg(QTime::currentTime().toString(u"HH:mm:ss"_s), tool, detail.left(80));
        m_ai->setText(tr("AI: %1").arg(tool + u' ' + detail.left(60)));
        if (!problem.isEmpty())
            line += u" – "_s + problem.left(120);
        m_aiCalls.prepend(line.toHtmlEscaped());
        m_aiCalls.resize(std::min<qsizetype>(m_aiCalls.size(), 30));
        m_ai->setToolTip(u"<p style='white-space:pre'>"_s + m_aiCalls.join(u"<br>"_s) + u"</p>"_s);
    });
    connect(m_core, &CoreClient::listening, this, &MainWindow::showListeners);
    connect(m_core, &CoreClient::storeProblem, this, [this](const QString &text) {
        m_banners->show(u"store"_s, tr("New requests are not being saved to the project: %1").arg(text), {}, false);
    });
    connect(m_core, &CoreClient::storeSolved, this, [this] {
        m_banners->show(u"store"_s, tr("Requests are being saved again. Some of those before are missing in the project."), {});
    });
    connect(m_core, &CoreClient::projectOpened, this, [this](quint64 request, const QString &path, bool temporary) {
        m_banners->remove(u"project"_s);
        m_banners->remove(u"store"_s); // It was about the one before.
        if (!temporary) {
            m_settings.addRecent(path);
            m_settings.save();
        }
        showProject();
        if (request != m_saving)
            return;
        m_saving = 0;
        if (QSettings settings; !settings.value(u"projects/reminded"_s).toBool()) {
            settings.setValue(u"projects/reminded"_s, true);
            m_banners->show(u"secrets"_s, tr("This file contains cookies and tokens from the sites you visited. Be careful whom you give it to."), {});
        }
        if (m_afterSaving)
            std::exchange(m_afterSaving, nullptr)();
    });
    connect(m_core, &CoreClient::failed, this, [this](quint64 request, const QString &text) {
        const bool saving = request == m_saving;
        if (saving) {
            m_saving = 0;
            m_afterSaving = nullptr;
        }
        m_banners->show(u"project"_s, saving ? tr("The project was not saved. %1").arg(text) : text, {});
    });
}

void MainWindow::start()
{
    applySettings(m_settings);
    offerLeftovers();
}

void MainWindow::applySettings(const AppSettings &settings)
{
    m_settings = settings;
    m_core->setBodyLimit(quint64(settings.bodyLimitMb) << 20);
    m_core->setPassthrough(settings.passthrough);
    m_core->setServers(settings.http2, settings.upstream);
    // Whoever is working through it would lose everything that it knows.
    if (settings.ai != m_aiAccess) {
        m_banners->remove(u"ai"_s);
        const QString problem = m_core->setAiAccess(settings.ai);
        m_aiAccess = problem.isEmpty() ? settings.ai : AiAccess();
        if (!problem.isEmpty())
            m_banners->show(u"ai"_s, tr("AI programs have no access. %1").arg(problem), {{tr("Settings"), [this] { openSettings(); }}});
        m_ai->setVisible(m_aiAccess.on);
        m_ai->setText(settings.ai.send ? tr("AI may read and send") : tr("AI may read"));
    }
    m_banners->remove(u"listening"_s);
    if (const QString error = m_core->listen(settings.listeners); !error.isEmpty())
        m_banners->show(u"listening"_s, error, {{tr("Change port"), [this] { openSettings(); }}});
}

void MainWindow::openSettings()
{
    SettingsDialog dialog(m_core, m_settings, this);
    if (dialog.exec() != QDialog::Accepted)
        return;
    const AppSettings settings = dialog.settings();
    settings.save();
    applySettings(settings);
}

void MainWindow::openBrowser()
{
    m_banners->remove(u"browser"_s);
    if (const QString error = m_core->openBrowser(m_settings.browser); !error.isEmpty())
        m_banners->show(u"browser"_s, error, {{tr("Settings"), [this] { openSettings(); }}});
}

void MainWindow::showListeners()
{
    QStringList working, broken;
    for (const Listener &listener : m_core->listeners()) {
        const QString address = listener.address.contains(u':') ? u"[%1]"_s.arg(listener.address) : listener.address;
        if (listener.error.isEmpty())
            working << u"%1:%2"_s.arg(address).arg(listener.port);
        else
            broken << listener.error;
    }
    m_listening->setText(working.isEmpty() ? tr("Proxy is not listening") : tr("Proxy on %1").arg(working.join(u", "_s)));
    if (broken.isEmpty())
        m_banners->remove(u"listening"_s);
    else
        m_banners->show(u"listening"_s, broken.join(u". "_s) + u'.', {{tr("Change port"), [this] { openSettings(); }}});
}

void MainWindow::showProject()
{
    const bool temporary = m_core->isTemporary();
    const QFileInfo file(m_core->projectPath());
    const QString name = temporary ? tr("Temporary project") : file.completeBaseName();
    setWindowTitle(u"%1 – %2"_s.arg(name, QApplication::applicationName()));
    m_project->setText(name);
    m_project->setToolTip(temporary ? tr("It is gone when SemiProxy is closed, unless you save it") : file.filePath());
    m_recent->clear();
    for (const QString &path : m_settings.recentProjects)
        m_recent->addAction(QString(path).replace(u'&', u"&&"_s), this, [this, path] { openPath(path); });
    m_recent->setEnabled(!m_recent->isEmpty());
}

void MainWindow::offerLeftovers()
{
    const QStringList left = m_core->leftovers();
    if (left.isEmpty())
        return;
    const QString text = left.size() == 1 ? tr("SemiProxy ended unexpectedly, and its project was not saved.")
                                          : tr("SemiProxy ended unexpectedly, and %1 projects were not saved. Recover opens the newest.").arg(left.size());
    m_banners->show(u"leftovers"_s, text,
                    {{tr("Recover"), [this, path = left.last()] { leaveProject([this, path] { m_core->recover(path); }); }},
                     {tr("Delete"), [this] { deleteLeftovers(); }}});
}

void MainWindow::deleteLeftovers()
{
    QMessageBox box(QMessageBox::Warning, QApplication::applicationName(), tr("Delete what was not saved?"), QMessageBox::Cancel, this);
    box.setInformativeText(tr("The requests in it cannot be brought back."));
    box.addButton(tr("Delete"), QMessageBox::DestructiveRole);
    if (box.exec() == QMessageBox::Cancel)
        offerLeftovers();
    else
        m_core->discardLeftovers();
}

void MainWindow::leaveProject(const std::function<void()> &then)
{
    if (m_core) {
        m_repeater->saveAll();
        m_intruder->saveAll();
    }
    if (!m_core)
        return then();
    const QList<AttackInfo> attacks = m_core->attacks();
    const bool running = std::ranges::any_of(attacks, [](const AttackInfo &attack) {
        return attack.phase == AttackInfo::Running || attack.phase == AttackInfo::Paused;
    });
    if (running) {
        QMessageBox box(QMessageBox::Question, QApplication::applicationName(), tr("Stop the attack?"), QMessageBox::Cancel, this);
        box.setInformativeText(tr("An attack of Intruder is still running. It ends with the project; what has come so far stays."));
        QPushButton *stop = box.addButton(tr("Stop"), QMessageBox::AcceptRole);
        box.exec();
        if (box.clickedButton() != stop)
            return;
    }
    const int tabs = m_repeater->count() + m_intruder->count();
    const bool empty = m_core->total() == 0 && tabs == 0 && attacks.isEmpty() && m_core->scope().isEmpty() && m_core->replaceRules().isEmpty();
    if (!m_core->isTemporary() || empty)
        return then();
    QMessageBox box(QMessageBox::Question, QApplication::applicationName(), tr("Save the project?"),
                    QMessageBox::Save | QMessageBox::Discard | QMessageBox::Cancel, this);
    box.button(QMessageBox::Discard)->setText(tr("Discard"));
    box.setInformativeText(tr("It is temporary. Without saving, its %1 requests, %2 tabs, %3 attacks and all of its rules are lost.")
                               .arg(m_core->total())
                               .arg(tabs)
                               .arg(attacks.size()));
    box.setDefaultButton(QMessageBox::Save);
    switch (box.exec()) {
    case QMessageBox::Save:
        m_afterSaving = then;
        saveAs();
        break;
    case QMessageBox::Discard:
        then();
        break;
    default:
        break;
    }
}

void MainWindow::newProject()
{
    leaveProject([this] { m_core->newProject(); });
}

void MainWindow::openProject()
{
    if (const QString path = m_pickFile(false); !path.isEmpty())
        openPath(path);
}

void MainWindow::openPath(const QString &path)
{
    leaveProject([this, path] { m_core->openProject(path); });
}

void MainWindow::saveAs()
{
    m_repeater->saveAll();
    m_intruder->saveAll();
    const QString path = m_pickFile(true);
    if (path.isEmpty())
        m_afterSaving = nullptr;
    else
        m_saving = m_core->saveAs(path);
}

void MainWindow::closeEvent(QCloseEvent *event)
{
    if (!m_leaving)
        leaveProject([this] { m_leaving = true; });
    if (m_leaving) {
        // They have no parent, and would keep the program running.
        if (m_core) {
            m_intruder->closeWindows();
            m_comparer->closeWindows();
        }
        return event->accept();
    }
    event->ignore();
    // After saving, which takes a moment.
    if (m_afterSaving)
        m_afterSaving = [this] {
            m_leaving = true;
            close();
        };
}

void MainWindow::setProxyPage(ProxyTab tab, QWidget *page)
{
    const bool shown = m_proxyTabs->currentIndex() == tab;
    const QString name = m_proxyTabs->tabText(tab);
    QWidget *old = m_proxyTabs->widget(tab);
    m_proxyTabs->removeTab(tab);
    delete old;
    m_proxyTabs->insertTab(tab, page, name);
    if (shown)
        m_proxyTabs->setCurrentIndex(tab);
}

// As in Burp one stays where one is, and sees that something is there.
void MainWindow::markTab(Tab tab, bool isNew)
{
    static const QString mark = u" •"_s;
    QString name = m_tabs->tabText(tab);
    if (name.endsWith(mark))
        name.chop(mark.size());
    m_tabs->setTabText(tab, isNew && currentTab() != tab ? name + mark : name);
}

void MainWindow::setTabPage(Tab tab, QWidget *page)
{
    const int current = m_tabs->currentIndex();
    const QString name = m_tabs->tabText(tab);
    QWidget *old = m_tabs->widget(tab);
    m_tabs->removeTab(tab);
    delete old;
    m_tabs->insertTab(tab, page, name);
    m_tabs->setCurrentIndex(current);
}

void MainWindow::showProxyTab(ProxyTab tab)
{
    m_tabs->setCurrentIndex(Proxy);
    m_proxyTabs->setCurrentIndex(tab);
}

QString MainWindow::proxyTabText(ProxyTab tab) const
{
    return m_proxyTabs->tabText(tab);
}

void MainWindow::showTab(Tab tab)
{
    m_tabs->setCurrentIndex(tab);
}

MainWindow::Tab MainWindow::currentTab() const
{
    return Tab(m_tabs->currentIndex());
}

QStringList MainWindow::tabTexts() const
{
    QStringList texts;
    for (int i = 0; i < m_tabs->count(); ++i)
        texts << m_tabs->tabText(i);
    return texts;
}

void MainWindow::makeProjectMenu()
{
    QMenu *project = menuBar()->addMenu(tr("&Project"));
    if (m_core) {
        project->addAction(tr("&New project"), QKeySequence::New, this, &MainWindow::newProject);
        project->addAction(tr("&Open project…"), QKeySequence::Open, this, &MainWindow::openProject);
        m_recent = project->addMenu(tr("Open &recent"));
        // Ctrl+S already looks for something in a message, as in Burp.
        project->addAction(tr("&Save as…"), Qt::CTRL | Qt::SHIFT | Qt::Key_S, this, &MainWindow::saveAs);
        project->addSeparator();
    }
    project->addAction(tr("E&xit"), this, &QWidget::close);
}

void MainWindow::makeIntruderMenu()
{
    QMenu *menu = menuBar()->addMenu(tr("&Intruder"));
    if (!m_intruder) {
        menu->addAction(tr("Not available yet"))->setEnabled(false);
        return;
    }
    menu->addAction(tr("&New attack"), this, [this] {
        showTab(Intruder);
        m_intruder->addEmpty();
    });
    menu->addSeparator();
    QMenu *results = menu->addMenu(tr("&Results")), *remove = menu->addMenu(tr("&Delete results"));
    connect(menu, &QMenu::aboutToShow, this, [this, results, remove] {
        results->clear();
        remove->clear();
        for (const AttackInfo &attack : m_core->attacks()) {
            const QString text = tr("%1: %2 requests on %3, %4")
                                     .arg(attack.name)
                                     .arg(attack.sent)
                                     .arg(attack.config[u"target"_s][u"host"_s].toString(),
                                          QLocale().toString(QDateTime::fromMSecsSinceEpoch(attack.startedMs), QLocale::ShortFormat));
            results->addAction(text, this, [this, id = attack.id] { m_intruder->showAttack(id); });
            remove->addAction(text, this, [this, id = attack.id, text] {
                QMessageBox box(QMessageBox::Question, QApplication::applicationName(), tr("Delete these results?"), QMessageBox::Cancel, this);
                box.setTextFormat(Qt::PlainText);
                box.setInformativeText(tr("%1. They cannot be brought back.").arg(text));
                QPushButton *button = box.addButton(tr("Delete"), QMessageBox::DestructiveRole);
                box.exec();
                if (box.clickedButton() == button)
                    m_intruder->deleteAttack(id);
            });
        }
        results->setEnabled(!results->isEmpty());
        remove->setEnabled(!remove->isEmpty());
    });
}

void MainWindow::makeRepeaterMenu()
{
    QMenu *menu = menuBar()->addMenu(tr("&Repeater"));
    if (!m_repeater) {
        menu->addAction(tr("Not available yet"))->setEnabled(false);
        return;
    }
    const auto toggle = [&](const QString &name, bool SendOptions::*field) {
        QAction *action = menu->addAction(name);
        action->setCheckable(true);
        action->setChecked(m_repeater->options().*field);
        connect(action, &QAction::toggled, this, [this, field](bool on) {
            SendOptions options = m_repeater->options();
            options.*field = on;
            m_repeater->setOptions(options);
        });
    };
    toggle(tr("Update &Content-Length"), &SendOptions::updateLength);
    toggle(tr("Close the connection &afterwards"), &SendOptions::closeConnection);
    QMenu *redirects = menu->addMenu(tr("&Follow redirections"));
    auto *choices = new QActionGroup(redirects);
    for (const auto &[choice, name] : {std::pair(Redirects::Never, tr("&Never")), std::pair(Redirects::SameHost, tr("&On-site only")),
                                       std::pair(Redirects::InScope, tr("&In-scope only")), std::pair(Redirects::Always, tr("&Always"))}) {
        QAction *action = redirects->addAction(name, this, [this, choice] {
            SendOptions options = m_repeater->options();
            options.redirects = choice;
            m_repeater->setOptions(options);
        });
        action->setCheckable(true);
        action->setChecked(m_repeater->options().redirects == choice);
        choices->addAction(action);
    }
    menu->addSeparator();
    menu->addAction(tr("New &request"), this, [this] {
        showTab(Repeater);
        m_repeater->addEmpty();
    });
}

void MainWindow::makeMenus()
{
    makeProjectMenu();

    makeIntruderMenu();
    makeRepeaterMenu();

    QMenu *view = menuBar()->addMenu(tr("&View"));
    QMenu *themes = view->addMenu(tr("&Theme"));
    auto *group = new QActionGroup(themes);
    for (const auto &[theme, name] : {std::pair(Theme::Graphite, tr("&Graphite")), std::pair(Theme::Paper, tr("&Paper"))}) {
        QAction *action = themes->addAction(name, this, [theme] {
            applyTheme(*qApp, theme);
            rememberTheme(theme);
        });
        action->setCheckable(true);
        action->setChecked(theme == currentTheme());
        group->addAction(action);
    }
    if (m_history) {
        QMenu *layouts = view->addMenu(tr("&Message layout"));
        auto *choices = new QActionGroup(layouts);
        for (const auto &[layout, name] : {std::pair(HistoryPage::SideBySide, tr("&Side by side")), std::pair(HistoryPage::Stacked, tr("&Top and bottom")),
                                           std::pair(HistoryPage::Tabs, tr("T&abs"))}) {
            QAction *action = layouts->addAction(name, this, [this, layout] {
                m_history->setMessageLayout(layout);
                m_siteMap->requests()->setMessageLayout(layout);
            });
            action->setCheckable(true);
            action->setChecked(layout == m_history->messageLayout());
            choices->addAction(action);
        }
    }
    view->addSeparator();
    for (const auto &[tab, key] : {std::pair(Target, Qt::Key_T), std::pair(Proxy, Qt::Key_P), std::pair(Intruder, Qt::Key_I), std::pair(Repeater, Qt::Key_R),
                                   std::pair(Decoder, Qt::Key_D), std::pair(Comparer, Qt::Key_C)})
        view->addAction(tr("Go to %1").arg(m_tabs->tabText(tab)), Qt::CTRL | Qt::SHIFT | key, this, [this, tab] { showTab(tab); });

    QMenu *help = menuBar()->addMenu(tr("&Help"));
    help->addAction(tr("%1 %2").arg(QApplication::applicationName(), QApplication::applicationVersion()))->setEnabled(false);
}

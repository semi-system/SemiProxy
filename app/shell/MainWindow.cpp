#include "MainWindow.h"

#include "CoreClient.h"
#include "HistoryPage.h"
#include "Tokens.h"

#include <QActionGroup>
#include <QApplication>
#include <QLabel>
#include <QMenuBar>
#include <QPushButton>
#include <QTabWidget>

using namespace Qt::StringLiterals;

static QWidget *notYet()
{
    auto *label = new QLabel(MainWindow::tr("Not available yet"));
    label->setAlignment(Qt::AlignCenter);
    label->setForegroundRole(QPalette::PlaceholderText);
    return label;
}

MainWindow::MainWindow(CoreClient *core, QWidget *parent)
    : QMainWindow(parent), m_core(core), m_tabs(new QTabWidget), m_proxyTabs(new QTabWidget)
{
    setWindowTitle(QApplication::applicationName());
    resize(1440, 860);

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
    settings->setEnabled(false);
    m_tabs->setCornerWidget(settings);
    setCentralWidget(m_tabs);

    if (core) {
        m_history = new HistoryPage(core);
        setProxyPage(HttpHistory, m_history);
    }
    makeMenus();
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

void MainWindow::makeMenus()
{
    QMenu *project = menuBar()->addMenu(tr("&Project"));
    project->addAction(tr("E&xit"), this, &QWidget::close);

    // Filled by the tools themselves once they are there.
    menuBar()->addMenu(tr("&Intruder"))->addAction(tr("Not available yet"))->setEnabled(false);
    menuBar()->addMenu(tr("&Repeater"))->addAction(tr("Not available yet"))->setEnabled(false);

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
    view->addSeparator();
    for (const auto &[tab, key] : {std::pair(Target, Qt::Key_T), std::pair(Proxy, Qt::Key_P), std::pair(Intruder, Qt::Key_I), std::pair(Repeater, Qt::Key_R)})
        view->addAction(tr("Go to %1").arg(m_tabs->tabText(tab)), Qt::CTRL | Qt::SHIFT | key, this, [this, tab] { showTab(tab); });

    QMenu *help = menuBar()->addMenu(tr("&Help"));
    help->addAction(tr("%1 %2").arg(QApplication::applicationName(), QApplication::applicationVersion()))->setEnabled(false);
}

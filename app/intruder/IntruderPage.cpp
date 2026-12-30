#include "IntruderPage.h"

#include "AttackWindow.h"
#include "CoreClient.h"
#include "IntruderTab.h"

using namespace Qt::StringLiterals;

IntruderPage::IntruderPage(CoreClient *core, QWidget *parent)
    : RequestTabs(tr("Send a request here from the history with Ctrl+I, or begin with an empty one."), tr("New attack"), parent), m_core(core)
{
    connect(core, &CoreClient::projectChanged, this, &IntruderPage::load);
    connect(core, &CoreClient::intruderTabAdded, this, [this](quint64 id) {
        for (const IntruderRequest &request : m_core->intruderTabs()) {
            if (request.id == id)
                add(request);
        }
        showLast();
    });
    load();
}

QList<IntruderTab *> IntruderPage::tabs() const
{
    QList<IntruderTab *> list;
    for (int i = 0; i < count(); ++i)
        list << qobject_cast<IntruderTab *>(page(i));
    return list;
}

QList<AttackWindow *> IntruderPage::windows() const
{
    QList<AttackWindow *> there;
    for (const QPointer<AttackWindow> &window : m_windows) {
        if (window)
            there << window;
    }
    return there;
}

void IntruderPage::load()
{
    // The attacks of the other project have ended with it.
    closeWindows();
    removeAll();
    for (const IntruderRequest &request : m_core->intruderTabs())
        add(request);
}

void IntruderPage::add(const IntruderRequest &request)
{
    auto *tab = new IntruderTab(m_core, request);
    connect(tab, &IntruderTab::started, this, &IntruderPage::showAttack);
    addPage(tab, request.name);
}

void IntruderPage::addEmpty()
{
    m_core->addIntruderTab({}, CoreClient::attackConfig({}, "GET /?id=1 HTTP/1.1\r\nHost: \r\n\r\n"));
}

AttackWindow *IntruderPage::showAttack(quint64 id)
{
    for (AttackWindow *window : windows()) {
        if (window->id() == id) {
            window->raise();
            window->activateWindow();
            return window;
        }
    }
    // Without a parent, or it would always be before the main window.
    auto *window = new AttackWindow(m_core, id, nullptr);
    m_windows.removeAll(nullptr);
    m_windows << window;
    window->show();
    return window;
}

IntruderPage::~IntruderPage()
{
    closeWindows();
}

void IntruderPage::closeWindows()
{
    qDeleteAll(windows());
    m_windows.clear();
}

void IntruderPage::deleteAttack(quint64 id)
{
    for (AttackWindow *window : windows()) {
        if (window->id() == id)
            delete window;
    }
    m_core->deleteAttack(id);
}

void IntruderPage::nameChanged(QWidget *page, const QString &name)
{
    qobject_cast<IntruderTab *>(page)->setName(name);
}

void IntruderPage::closed(QWidget *page)
{
    m_core->closeIntruderTab(qobject_cast<IntruderTab *>(page)->id());
}

void IntruderPage::saveAll()
{
    for (IntruderTab *tab : tabs())
        tab->save();
}

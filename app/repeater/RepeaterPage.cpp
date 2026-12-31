#include "RepeaterPage.h"

#include "CoreClient.h"
#include "RepeaterTab.h"

#include <QSettings>

using namespace Qt::StringLiterals;

RepeaterPage::RepeaterPage(CoreClient *core, QWidget *parent)
    : RequestTabs(tr("Send a request here from the history with Ctrl+R, or begin with an empty one."), tr("New request"), parent), m_core(core)
{
    const QSettings settings;
    m_options.updateLength = settings.value(u"repeater/updateLength"_s, m_options.updateLength).toBool();
    m_options.closeConnection = settings.value(u"repeater/closeConnection"_s, m_options.closeConnection).toBool();
    m_options.redirects = Redirects(std::clamp(settings.value(u"repeater/redirects"_s, 0).toInt(), 0, 3));

    connect(core, &CoreClient::projectChanged, this, &RepeaterPage::load);
    connect(core, &CoreClient::repeaterTabAdded, this, [this](quint64 id) {
        for (const RepeaterRequest &request : m_core->repeaterTabs()) {
            if (request.id == id)
                add(request);
        }
        showLast();
    });
    connect(core, &CoreClient::repeaterDone, this, [this](quint64 id, quint64 entry) {
        for (RepeaterTab *tab : tabs()) {
            if (tab->id() == id)
                tab->done(entry);
        }
    });
    load();
}

QList<RepeaterTab *> RepeaterPage::tabs() const
{
    QList<RepeaterTab *> list;
    for (int i = 0; i < count(); ++i)
        list << qobject_cast<RepeaterTab *>(page(i));
    return list;
}

void RepeaterPage::load()
{
    // Nothing of these is saved: they belong to a project that is gone.
    removeAll();
    for (const RepeaterRequest &request : m_core->repeaterTabs())
        add(request);
}

void RepeaterPage::add(const RepeaterRequest &request)
{
    auto *tab = new RepeaterTab(m_core, request);
    tab->setOptions(m_options);
    addPage(tab, request.name);
}

void RepeaterPage::addEmpty()
{
    RepeaterRequest request;
    request.request = "GET / HTTP/1.1\r\nHost: \r\n\r\n";
    m_core->addRepeaterTab(request);
}

void RepeaterPage::nameChanged(QWidget *page, const QString &name)
{
    qobject_cast<RepeaterTab *>(page)->setName(name);
}

void RepeaterPage::closed(QWidget *page)
{
    m_core->closeRepeaterTab(qobject_cast<RepeaterTab *>(page)->id());
}

QString RepeaterPage::whatIsLost(QWidget *page) const
{
    const int count = qobject_cast<RepeaterTab *>(page)->entryCount();
    return count == 0 ? QString() : count == 1 ? tr("The request that was sent from it, and its answer, are deleted.")
                                               : tr("The %1 requests that were sent from it, and their answers, are deleted.").arg(count);
}

void RepeaterPage::saveAll()
{
    for (RepeaterTab *tab : tabs())
        tab->save();
}

void RepeaterPage::setOptions(const SendOptions &options)
{
    m_options = options;
    for (RepeaterTab *tab : tabs())
        tab->setOptions(options);
    QSettings settings;
    settings.setValue(u"repeater/updateLength"_s, options.updateLength);
    settings.setValue(u"repeater/closeConnection"_s, options.closeConnection);
    settings.setValue(u"repeater/redirects"_s, int(options.redirects));
}

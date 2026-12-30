#include "RepeaterPage.h"

#include "CoreClient.h"
#include "RepeaterTab.h"
#include "Tokens.h"

#include <QInputDialog>
#include <QLabel>
#include <QMenu>
#include <QPushButton>
#include <QSettings>
#include <QStackedWidget>
#include <QTabBar>
#include <QTabWidget>
#include <QVBoxLayout>

using namespace Qt::StringLiterals;

RepeaterPage::RepeaterPage(CoreClient *core, QWidget *parent) : QWidget(parent), m_core(core), m_stack(new QStackedWidget), m_tabs(new QTabWidget)
{
    const QSettings settings;
    m_options.updateLength = settings.value(u"repeater/updateLength"_s, m_options.updateLength).toBool();
    m_options.closeConnection = settings.value(u"repeater/closeConnection"_s, m_options.closeConnection).toBool();
    m_options.redirects = Redirects(std::clamp(settings.value(u"repeater/redirects"_s, 0).toInt(), 0, 3));

    auto *empty = new QWidget;
    auto *middle = new QVBoxLayout(empty);
    auto *text = new QLabel(tr("Send a request here from the history with Ctrl+R, or begin with an empty one."));
    text->setAlignment(Qt::AlignCenter);
    text->setForegroundRole(QPalette::PlaceholderText);
    auto *begin = new QPushButton(tr("New request"));
    begin->setProperty("primary", true);
    middle->addStretch();
    middle->addWidget(text);
    middle->addSpacing(tokens().gap);
    middle->addWidget(begin, 0, Qt::AlignHCenter);
    middle->addStretch();

    m_tabs->setDocumentMode(true);
    m_tabs->setTabsClosable(true);
    auto *add = new QPushButton(tr("New request"));
    add->setProperty("flat", true);
    m_tabs->setCornerWidget(add);
    m_stack->addWidget(empty);
    m_stack->addWidget(m_tabs);
    auto *all = new QVBoxLayout(this);
    all->setContentsMargins(0, 0, 0, 0);
    all->addWidget(m_stack);

    connect(begin, &QPushButton::clicked, this, &RepeaterPage::addEmpty);
    connect(add, &QPushButton::clicked, this, &RepeaterPage::addEmpty);
    connect(m_tabs, &QTabWidget::tabCloseRequested, this, &RepeaterPage::close);
    connect(m_tabs->tabBar(), &QTabBar::tabBarDoubleClicked, this, &RepeaterPage::askForName);
    m_tabs->tabBar()->setContextMenuPolicy(Qt::CustomContextMenu);
    connect(m_tabs->tabBar(), &QWidget::customContextMenuRequested, this, [this](const QPoint &place) {
        const int index = m_tabs->tabBar()->tabAt(place);
        if (index < 0)
            return;
        QMenu menu;
        menu.addAction(tr("Rename…"), this, [this, index] { askForName(index); });
        menu.addAction(tr("Close"), this, [this, index] { close(index); });
        menu.exec(m_tabs->tabBar()->mapToGlobal(place));
    });
    connect(core, &CoreClient::projectChanged, this, &RepeaterPage::load);
    connect(core, &CoreClient::repeaterTabAdded, this, [this](quint64 id) {
        for (const RepeaterRequest &request : m_core->repeaterTabs()) {
            if (request.id == id)
                this->add(request);
        }
        showTabs();
        m_tabs->setCurrentIndex(m_tabs->count() - 1);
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
    for (int i = 0; i < m_tabs->count(); ++i)
        list << qobject_cast<RepeaterTab *>(m_tabs->widget(i));
    return list;
}

QStringList RepeaterPage::names() const
{
    QStringList names;
    for (int i = 0; i < m_tabs->count(); ++i)
        names << m_tabs->tabText(i).replace(u"&&"_s, u"&"_s);
    return names;
}

void RepeaterPage::load()
{
    // Nothing of these is saved: they belong to a project that is gone.
    while (m_tabs->count() > 0)
        delete m_tabs->widget(0);
    for (const RepeaterRequest &request : m_core->repeaterTabs())
        add(request);
    showTabs();
}

void RepeaterPage::add(const RepeaterRequest &request)
{
    auto *tab = new RepeaterTab(m_core, request);
    tab->setOptions(m_options);
    m_tabs->addTab(tab, QString(request.name).replace(u'&', u"&&"_s));
}

void RepeaterPage::addEmpty()
{
    RepeaterRequest request;
    request.request = "GET / HTTP/1.1\r\nHost: \r\n\r\n";
    m_core->addRepeaterTab(request);
}

void RepeaterPage::rename(int index, const QString &name)
{
    if (name.trimmed().isEmpty() || index < 0 || index >= m_tabs->count())
        return;
    m_tabs->setTabText(index, name.trimmed().replace(u'&', u"&&"_s));
    tabs()[index]->setName(name.trimmed());
}

void RepeaterPage::askForName(int index)
{
    if (index < 0)
        return;
    bool fine = false;
    const QString name = QInputDialog::getText(this, tr("Rename"), tr("Name of this tab"), QLineEdit::Normal, names().value(index), &fine);
    if (fine)
        rename(index, name);
}

void RepeaterPage::close(int index)
{
    if (index < 0 || index >= m_tabs->count())
        return;
    RepeaterTab *tab = tabs()[index];
    m_core->closeRepeaterTab(tab->id());
    delete tab;
    showTabs();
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

void RepeaterPage::showTabs()
{
    m_stack->setCurrentIndex(m_tabs->count() > 0 ? 1 : 0);
}

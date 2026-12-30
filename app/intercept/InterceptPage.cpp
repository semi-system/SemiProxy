#include "InterceptPage.h"

#include "CoreClient.h"
#include "MessageEditor.h"
#include "MessagePane.h"
#include "Tokens.h"

#include <QAction>
#include <QDateTime>
#include <QHBoxLayout>
#include <QHeaderView>
#include <QLabel>
#include <QMenu>
#include <QPushButton>
#include <QSettings>
#include <QShortcut>
#include <QSplitter>
#include <QStackedWidget>
#include <QTableWidget>
#include <QUrl>
#include <QVBoxLayout>

#include <algorithm>

using namespace Qt::StringLiterals;

InterceptPage::InterceptPage(CoreClient *core, QWidget *parent)
    : QWidget(parent), m_core(core), m_forward(new QPushButton(tr("Forward"))), m_drop(new QPushButton(tr("Drop"))),
      m_toggle(new QPushButton), m_all(new QPushButton(tr("Forward all"))), m_rules(new QPushButton(tr("Rules"))),
      m_emptyAction(new QPushButton), m_stack(new QStackedWidget), m_queue(new QTableWidget),
      m_pane(new MessagePane(tr("Message"), MessagePane::Editor)), m_emptyText(new QLabel)
{
    const Tokens &t = tokens();
    auto *bar = new QHBoxLayout;
    bar->setContentsMargins(12, 7, 12, 7);
    bar->setSpacing(t.gap);
    m_forward->setObjectName(u"forward"_s);
    m_forward->setProperty("primary", true);
    m_forward->setToolTip(tr("Ctrl+F"));
    m_drop->setObjectName(u"drop"_s);
    m_toggle->setObjectName(u"toggle"_s);
    m_toggle->setCheckable(true);
    m_toggle->setToolTip(tr("Ctrl+T"));
    auto *menu = new QMenu(m_rules);
    const auto rule = [&](const QString &name, bool InterceptRules::*field) {
        QAction *action = menu->addAction(name);
        action->setCheckable(true);
        connect(action, &QAction::triggered, this, [this, field](bool on) {
            InterceptRules rules = m_core->intercept();
            rules.*field = on;
            setRules(rules);
        });
        connect(m_core, &CoreClient::interceptChanged, action, [this, action, field] { action->setChecked(m_core->intercept().*field); });
    };
    rule(tr("Responses as well"), &InterceptRules::responses);
    rule(tr("Only what is in scope"), &InterceptRules::inScopeOnly);
    rule(tr("Not pictures, fonts, styles and scripts"), &InterceptRules::skipStatic);
    m_rules->setMenu(menu);
    auto *browser = new QPushButton(tr("Open browser"));
    connect(browser, &QPushButton::clicked, this, &InterceptPage::browserWanted);
    for (QPushButton *button : {m_forward, m_drop, m_toggle, m_all, m_rules})
        bar->addWidget(button);
    bar->addStretch();
    bar->addWidget(browser);

    m_queue->setColumnCount(6);
    m_queue->setHorizontalHeaderLabels({tr("Time"), tr("Type"), tr("Method"), tr("URL"), tr("Status"), tr("Length")});
    m_queue->setSelectionBehavior(QTableWidget::SelectRows);
    m_queue->setSelectionMode(QTableWidget::SingleSelection);
    m_queue->setEditTriggers(QTableWidget::NoEditTriggers);
    m_queue->setShowGrid(false);
    m_queue->setWordWrap(false);
    m_queue->verticalHeader()->hide();
    m_queue->verticalHeader()->setSectionResizeMode(QHeaderView::Fixed);
    m_queue->verticalHeader()->setMinimumSectionSize(t.rowHeight);
    m_queue->verticalHeader()->setDefaultSectionSize(t.rowHeight);
    m_queue->horizontalHeader()->setHighlightSections(false);
    m_queue->horizontalHeader()->setDefaultAlignment(Qt::AlignLeft | Qt::AlignVCenter);
    const QList<int> widths{84, 84, 84, 700, 78, 90};
    for (int i = 0; i < widths.size(); ++i)
        m_queue->setColumnWidth(i, widths[i]);
    m_queue->horizontalHeader()->setSectionResizeMode(3, QHeaderView::Stretch);

    auto *split = new QSplitter(Qt::Vertical);
    split->setChildrenCollapsible(false);
    split->addWidget(m_queue);
    split->addWidget(m_pane);
    split->setStretchFactor(0, 1);
    split->setStretchFactor(1, 3);

    auto *empty = new QWidget;
    auto *middle = new QVBoxLayout(empty);
    m_emptyText->setAlignment(Qt::AlignCenter);
    m_emptyText->setForegroundRole(QPalette::PlaceholderText);
    m_emptyAction->setObjectName(u"emptyAction"_s);
    m_emptyAction->setProperty("primary", true);
    middle->addStretch();
    middle->addWidget(m_emptyText);
    middle->addSpacing(t.gap);
    middle->addWidget(m_emptyAction, 0, Qt::AlignHCenter);
    middle->addStretch();
    m_stack->addWidget(empty);
    m_stack->addWidget(split);

    auto *all = new QVBoxLayout(this);
    all->setContentsMargins(0, 0, 0, 0);
    all->setSpacing(0);
    all->addLayout(bar);
    all->addWidget(m_stack, 1);

    connect(m_forward, &QPushButton::clicked, this, &InterceptPage::forward);
    connect(m_drop, &QPushButton::clicked, this, &InterceptPage::drop);
    connect(m_toggle, &QPushButton::clicked, this, &InterceptPage::toggle);
    connect(m_all, &QPushButton::clicked, this, [this] {
        forwardEdits();
        m_core->forwardAll();
    });
    connect(m_emptyAction, &QPushButton::clicked, this, [this] {
        if (m_core->intercept().enabled)
            emit browserWanted();
        else
            toggle();
    });
    connect(new QShortcut(Qt::CTRL | Qt::Key_F, this), &QShortcut::activated, this, &InterceptPage::forward);
    connect(new QShortcut(Qt::CTRL | Qt::Key_R, this), &QShortcut::activated, this, [this] { sendTo(false); });
    connect(new QShortcut(Qt::CTRL | Qt::Key_I, this), &QShortcut::activated, this, [this] { sendTo(true); });
    connect(m_queue, &QTableWidget::currentCellChanged, this, [this](int row) {
        if (const QTableWidgetItem *item = m_queue->item(row, 0))
            choose(item->data(Qt::UserRole).toULongLong());
    });
    connect(m_pane, &MessagePane::menuWanted, this, [this](QMenu *menu) {
        menu->addAction(tr("Send to Intruder") + u'\t' + tr("Ctrl+I"), this, [this] { sendTo(true); });
        menu->addAction(tr("Send to Repeater") + u'\t' + tr("Ctrl+R"), this, [this] { sendTo(false); });
        QAction *response = menu->addAction(tr("Hold the response to this request"));
        response->setCheckable(true);
        response->setChecked(m_wantResponse.contains(m_id));
        connect(response, &QAction::triggered, this, [this, id = m_id](bool on) {
            if (on)
                m_wantResponse.insert(id);
            else
                m_wantResponse.remove(id);
        });
    });
    connect(m_core, &CoreClient::heldChanged, this, &InterceptPage::showQueue);
    connect(m_core, &CoreClient::interceptChanged, this, &InterceptPage::showState);

    const QSettings settings;
    InterceptRules rules;
    rules.responses = settings.value(u"intercept/responses"_s, rules.responses).toBool();
    rules.inScopeOnly = settings.value(u"intercept/inScopeOnly"_s, rules.inScopeOnly).toBool();
    rules.skipStatic = settings.value(u"intercept/skipStatic"_s, rules.skipStatic).toBool();
    m_core->setIntercept(rules);
    showQueue();
}

void InterceptPage::sendTo(bool intruder)
{
    const auto held = std::ranges::find(m_core->held(), m_id, &HeldMessage::id);
    if (held == m_core->held().end() || held->response)
        return;
    const QUrl url(held->url);
    const bool tls = url.scheme() == u"https"_s;
    const Target target{url.host(), quint16(url.port(tls ? 443 : 80)), tls, false, {}};
    if (intruder)
        m_core->addIntruderTab({}, CoreClient::attackConfig(target, m_pane->bytes()));
    else
        m_core->addRepeaterTab({0, {}, target, m_pane->bytes()});
}

void InterceptPage::setRules(const InterceptRules &rules)
{
    QSettings settings;
    settings.setValue(u"intercept/responses"_s, rules.responses);
    settings.setValue(u"intercept/inScopeOnly"_s, rules.inScopeOnly);
    settings.setValue(u"intercept/skipStatic"_s, rules.skipStatic);
    m_core->setIntercept(rules);
}

void InterceptPage::toggle()
{
    InterceptRules rules = m_core->intercept();
    rules.enabled = !rules.enabled;
    // Turning it off lets everything go as it came.
    if (!rules.enabled)
        forwardEdits();
    m_core->setIntercept(rules);
}

QString InterceptPage::emptyText() const
{
    return m_stack->currentIndex() == 0 ? m_emptyText->text() : QString();
}

void InterceptPage::showState()
{
    const bool on = m_core->intercept().enabled;
    m_toggle->setText(on ? tr("Intercept on") : tr("Intercept off"));
    m_toggle->setChecked(on);
    m_emptyText->setText(on ? tr("Requests wait here until you forward them.") : tr("Intercept is off. Everything passes without waiting."));
    m_emptyAction->setText(on ? tr("Open browser") : tr("Turn on"));
    const bool held = m_id != 0;
    for (QPushButton *button : {m_forward, m_drop, m_all})
        button->setEnabled(held);
    m_stack->setCurrentIndex(held ? 1 : 0);
}

void InterceptPage::showQueue()
{
    const QList<HeldMessage> &held = m_core->held();
    {
        const QSignalBlocker quiet(m_queue);
        m_queue->setRowCount(int(held.size()));
        for (int row = 0; row < held.size(); ++row) {
            const HeldMessage &message = held[row];
            const QStringList texts{QDateTime::fromMSecsSinceEpoch(message.sinceMs).toString(u"HH:mm:ss"_s),
                                    message.response ? tr("Response") : tr("Request"), message.method, message.url,
                                    message.status ? QString::number(message.status) : QString(), QString::number(message.length)};
            for (int column = 0; column < texts.size(); ++column) {
                auto *item = new QTableWidgetItem(texts[column]);
                item->setData(Qt::UserRole, message.id);
                m_queue->setItem(row, column, item);
            }
        }
    }
    const auto there = [&](quint64 id) { return std::ranges::find(held, id, &HeldMessage::id) != held.end(); };
    m_answered.removeIf([&](quint64 id) { return !there(id); });
    m_wantResponse.removeIf([&](quint64 id) { return !there(id); });
    m_drafts.removeIf([&](std::pair<const quint64 &, QByteArray &> draft) { return !there(draft.first); });
    // Whoever is typing must not be disturbed by others that come and go.
    if (m_id && there(m_id) && !m_answered.contains(m_id)) {
        choose(m_id);
        showState();
    } else {
        m_id = 0;
        chooseNext();
    }
}

void InterceptPage::chooseNext()
{
    const QList<HeldMessage> &held = m_core->held();
    const auto next = std::ranges::find_if(held, [this](const HeldMessage &message) { return !m_answered.contains(message.id); });
    if (next != held.end()) {
        choose(next->id);
    } else {
        m_id = 0;
        m_original.clear();
        m_pane->clear();
    }
    showState();
}

void InterceptPage::choose(quint64 id)
{
    if (id != m_id) {
        if (m_id && !m_answered.contains(m_id))
            m_drafts[m_id] = m_pane->bytes();
        m_id = id;
        m_original = m_core->heldContent(id);
        m_pane->setMessage({m_drafts.value(id, m_original), {}, {}, {}});
    }
    const QSignalBlocker quiet(m_queue);
    for (int row = 0; row < m_queue->rowCount(); ++row) {
        if (m_queue->item(row, 0)->data(Qt::UserRole).toULongLong() == id)
            m_queue->selectRow(row);
    }
}

void InterceptPage::forward()
{
    if (!m_id)
        return;
    const QByteArray bytes = m_pane->bytes();
    const bool changed = bytes != m_original;
    m_core->forward(m_id, changed ? std::optional(bytes) : std::nullopt, m_wantResponse.contains(m_id));
    m_answered.insert(m_id);
    m_id = 0;
    chooseNext();
}

// Whatever was changed goes on like that, also what is not shown now.
void InterceptPage::forwardEdits()
{
    const QList<HeldMessage> held = m_core->held();
    for (const HeldMessage &message : held) {
        const quint64 id = message.id;
        if (m_answered.contains(id) || (id != m_id && !m_drafts.contains(id)))
            continue;
        const QByteArray bytes = id == m_id ? m_pane->bytes() : m_drafts.value(id);
        if (bytes == m_core->heldContent(id))
            continue;
        m_core->forward(id, bytes, m_wantResponse.contains(id));
        m_answered.insert(id);
    }
}

void InterceptPage::drop()
{
    if (!m_id)
        return;
    m_core->dropHeld(m_id);
    m_answered.insert(m_id);
    m_id = 0;
    chooseNext();
}

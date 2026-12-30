#include "HistoryPage.h"

#include "CoreClient.h"
#include "HistoryModel.h"
#include "MessagePane.h"
#include "Tokens.h"

#include <QActionGroup>
#include <QClipboard>
#include <QGuiApplication>
#include <QHBoxLayout>
#include <QHeaderView>
#include <QInputDialog>
#include <QLabel>
#include <QLineEdit>
#include <QMenu>
#include <QPushButton>
#include <QScrollBar>
#include <QSettings>
#include <QShortcut>
#include <QSplitter>
#include <QStackedWidget>
#include <QStyledItemDelegate>
#include <QTabWidget>
#include <QTableView>
#include <QTimer>
#include <QVBoxLayout>

#include <tuple>
#include <utility>

using namespace Qt::StringLiterals;

class HistoryTable : public QTableView
{
public:
    using QTableView::updateGeometries;
};

// From here on a response that is still arriving is not shown again until it is complete.
static const quint64 LARGE = 5 << 20;

// The chosen row keeps the colours of its text.
class RowDelegate : public QStyledItemDelegate
{
public:
    using QStyledItemDelegate::QStyledItemDelegate;

protected:
    void initStyleOption(QStyleOptionViewItem *option, const QModelIndex &index) const override
    {
        QStyledItemDelegate::initStyleOption(option, index);
        option->palette.setBrush(QPalette::HighlightedText, option->palette.brush(QPalette::Text));
    }
};

// A menu of things that can be on or off, on a button that tells how many are on.
static QPushButton *bitButton(const QString &name, const QStringList &choices)
{
    auto *button = new QPushButton(name);
    auto *menu = new QMenu(button);
    for (qsizetype i = 0; i < choices.size(); ++i) {
        QAction *action = menu->addAction(choices[i]);
        action->setCheckable(true);
        action->setData(1 << i);
    }
    button->setMenu(menu);
    return button;
}

static quint8 bitsOf(const QPushButton *button)
{
    quint8 bits = 0;
    for (const QAction *action : button->menu()->actions())
        bits |= action->isChecked() ? quint8(action->data().toInt()) : 0;
    return bits;
}

HistoryPage::HistoryPage(CoreClient *core, QWidget *parent)
    : QWidget(parent), m_core(core), m_model(new HistoryModel(core, this)), m_table(new HistoryTable), m_request(new MessagePane(tr("Request"))),
      m_response(new MessagePane(tr("Response"))), m_split(new QSplitter(Qt::Vertical)), m_messages(new QSplitter), m_tabs(new QTabWidget),
      m_stack(new QStackedWidget), m_bar(new QWidget), m_text(new QLineEdit), m_count(new QLabel), m_problem(new QLabel), m_emptyText(new QLabel),
      m_typing(new QTimer(this)), m_reload(new QTimer(this))
{
    makeBar();
    makeTable();
    m_request->setObjectName(u"requestPane"_s);
    m_response->setObjectName(u"responsePane"_s);
    m_messages->setObjectName(u"messages"_s);

    auto *empty = new QWidget;
    auto *middle = new QVBoxLayout(empty);
    m_emptyText->setAlignment(Qt::AlignCenter);
    m_emptyAction = new QPushButton;
    m_emptyAction->setObjectName(u"emptyAction"_s);
    m_emptyAction->setProperty("primary", true);
    middle->addStretch();
    middle->addWidget(m_emptyText);
    middle->addSpacing(tokens().gap);
    middle->addWidget(m_emptyAction, 0, Qt::AlignHCenter);
    middle->addStretch();
    connect(m_emptyAction, &QPushButton::clicked, this, [this] {
        if (m_core->total() > 0)
            clearFilter();
        else
            emit browserWanted();
    });
    m_stack->addWidget(empty);
    m_stack->addWidget(m_table);

    m_tabs->setDocumentMode(true);
    m_messages->setChildrenCollapsible(false);
    m_split->setChildrenCollapsible(false);
    m_split->addWidget(m_stack);
    m_split->addWidget(m_messages);
    m_split->addWidget(m_tabs);
    m_split->setStretchFactor(0, 2);
    m_split->setStretchFactor(1, 3);
    m_split->setStretchFactor(2, 3);

    auto *all = new QVBoxLayout(this);
    all->setContentsMargins(0, 0, 0, 0);
    all->setSpacing(0);
    all->addWidget(m_bar);
    all->addWidget(m_split, 1);

    const QSettings settings;
    setMessageLayout(MessageLayout(std::clamp(settings.value(u"history/layout"_s).toInt(), 0, int(Tabs))));
    m_messages->restoreState(settings.value(u"history/messages"_s).toByteArray());
    m_messages->setOrientation(m_layout == Stacked ? Qt::Vertical : Qt::Horizontal);
    m_split->restoreState(settings.value(u"history/split"_s).toByteArray());

    m_reload->setSingleShot(true);
    m_reload->setInterval(300);
    connect(m_reload, &QTimer::timeout, this, [this] { loadMessages(true); });
    connect(core, &CoreClient::rowChanged, this, [this](quint64 id) {
        if (id != m_id)
            return;
        const HistoryRow now = m_model->row(int(m_core->position(id)));
        const auto parts = [](const HistoryRow &row) { return std::tie(row.state, row.status, row.length, row.edited); };
        if (now.id != id || parts(now) == parts(m_shown))
            return; // Notes, for example, are not part of a message.
        // While a response is still arriving there is no need to follow every piece of it, and none at all of a large one.
        if (now.state == HistoryRow::Running && m_shown.length > LARGE)
            return;
        if (m_loading > 0)
            m_again = true;
        else if (!m_reload->isActive())
            m_reload->start();
    });
    connect(core, &CoreClient::messageReady, this, [this](quint64 request, bool, const MessageView &message) {
        // Only the last ones that were asked for: the user may have gone on already.
        const auto which = m_sameRow ? MessagePane::SameMessage : MessagePane::AnotherMessage;
        if (request == m_requestLoad) {
            m_request->setMessage(message, which);
            m_request->setVersions(message.versions, m_editedRequest);
        } else if (request == m_responseLoad) {
            m_response->setMessage(message, which);
            m_response->setVersions(message.versions, m_editedResponse);
        } else {
            return;
        }
        loaded();
    });
    connect(m_request, &MessagePane::versionChosen, this, [this](bool edited) {
        m_editedRequest = edited;
        loadMessages(true);
    });
    connect(m_response, &MessagePane::versionChosen, this, [this](bool edited) {
        m_editedResponse = edited;
        loadMessages(true);
    });
    for (MessagePane *pane : {m_request, m_response}) {
        connect(pane, &MessagePane::menuWanted, this, [this](QMenu *menu) {
            menu->addAction(tr("Send to Repeater") + u'\t' + tr("Ctrl+R"), this, &HistoryPage::sendToRepeater)->setEnabled(m_id != 0);
        });
    }
    connect(new QShortcut(Qt::CTRL | Qt::Key_R, this), &QShortcut::activated, this, &HistoryPage::sendToRepeater);
    connect(core, &CoreClient::failed, this, [this](quint64 request) {
        if (request == m_requestLoad || request == m_responseLoad)
            loaded();
    });
    connect(core, &CoreClient::filterFailed, this, [this](const QString &text) {
        m_problem->setText(text);
        m_text->setProperty("wrong", true);
        m_text->update();
    });
    connect(core, &CoreClient::projectChanged, this, [this] {
        m_id = 0;
        m_requestLoad = m_responseLoad = 0;
        m_table->clearSelection();
        m_request->clear();
        m_response->clear();
        showCount();
    });
    connect(core, &CoreClient::viewChanged, this, [this] {
        m_problem->clear();
        m_text->setProperty("wrong", false);
        m_text->update();
        showCount();
    });
    showCount();
}

HistoryPage::~HistoryPage()
{
    QSettings settings;
    settings.setValue(u"history/split"_s, m_split->saveState());
    settings.setValue(u"history/messages"_s, m_messages->saveState());
    settings.setValue(u"history/layout"_s, int(m_layout));
    settings.setValue(u"history/columns"_s, m_table->horizontalHeader()->saveState());
}

void HistoryPage::makeBar()
{
    auto *row = new QHBoxLayout(m_bar);
    row->setContentsMargins(12, 7, 12, 7);
    row->setSpacing(tokens().gap);
    m_text->setObjectName(u"filter"_s);
    m_text->setPlaceholderText(tr("Filter by words, such as: orders 403 POST"));
    m_text->setClearButtonEnabled(true);
    m_inScope = new QPushButton(tr("In scope"));
    m_inScope->setObjectName(u"inScope"_s);
    m_inScope->setToolTip(tr("Show only what is in scope, see Target"));
    m_regex = new QPushButton(tr("Regex"));
    m_regex->setObjectName(u"regex"_s);
    m_bodies = new QPushButton(tr("Search messages"));
    m_bodies->setToolTip(tr("Look into headers and bodies as well, which takes longer"));
    for (QPushButton *button : {m_inScope, m_regex, m_bodies}) {
        button->setCheckable(true);
        connect(button, &QPushButton::toggled, this, &HistoryPage::applyFilter);
    }
    m_statuses = bitButton(tr("Status"), {tr("1xx Information"), tr("2xx Success"), tr("3xx Redirect"), tr("4xx Client error"),
                                          tr("5xx Server error"), tr("No response")});
    m_mimes = bitButton(tr("MIME"), {tr("HTML"), tr("Script"), tr("CSS"), tr("JSON"), tr("XML"), tr("Image"), tr("Text"), tr("Other")});
    for (QPushButton *button : {m_statuses, m_mimes}) {
        for (QAction *action : button->menu()->actions())
            connect(action, &QAction::toggled, this, &HistoryPage::applyFilter);
    }
    auto *browser = new QPushButton(tr("Open browser"));
    connect(browser, &QPushButton::clicked, this, &HistoryPage::browserWanted);
    m_problem->setTextFormat(Qt::PlainText);
    const auto recolor = [this] {
        QPalette dim, wrong;
        dim.setColor(QPalette::WindowText, tokens().dim);
        wrong.setColor(QPalette::WindowText, tokens().s5);
        m_count->setPalette(dim);
        m_problem->setPalette(wrong);
        m_emptyText->setPalette(dim);
    };
    recolor();
    connect(themeNotifier(), &ThemeNotifier::changed, this, recolor);

    row->addWidget(m_text, 1);
    row->addWidget(m_problem);
    for (QPushButton *button : {m_inScope, m_regex, m_bodies, m_statuses, m_mimes})
        row->addWidget(button);
    row->addWidget(m_count);
    row->addWidget(browser);

    m_typing->setSingleShot(true);
    m_typing->setInterval(200);
    connect(m_text, &QLineEdit::textChanged, m_typing, qOverload<>(&QTimer::start));
    connect(m_typing, &QTimer::timeout, this, &HistoryPage::applyFilter);
}

void HistoryPage::makeTable()
{
    m_table->setModel(m_model);
    m_table->setItemDelegate(new RowDelegate(m_table));
    m_table->setSelectionBehavior(QTableView::SelectRows);
    m_table->setSelectionMode(QTableView::SingleSelection);
    m_table->setShowGrid(false);
    m_table->setWordWrap(false);
    m_table->setTabKeyNavigation(false);
    m_table->setHorizontalScrollMode(QTableView::ScrollPerPixel);
    m_table->setContextMenuPolicy(Qt::CustomContextMenu);
    m_table->verticalHeader()->hide();
    m_table->verticalHeader()->setSectionResizeMode(QHeaderView::Fixed);
    m_table->verticalHeader()->setMinimumSectionSize(tokens().rowHeight);
    m_table->verticalHeader()->setDefaultSectionSize(tokens().rowHeight);

    QHeaderView *header = m_table->horizontalHeader();
    header->setHighlightSections(false);
    header->setSectionsMovable(true);
    header->setMinimumSectionSize(36);
    const QList<int> widths{58, 175, 84, 262, 82, 78, 78, 84, 74, 112, 96, 72, 96, 74};
    for (int i = 0; i < HistoryModel::Columns; ++i)
        header->resizeSection(i, widths[i]);
    header->restoreState(QSettings().value(u"history/columns"_s).toByteArray());
    // The order of the rows itself starts anew every time, as everybody expects the newest at the end.
    header->setSortIndicator(HistoryModel::Number, Qt::AscendingOrder);
    m_table->setSortingEnabled(true);

    connect(m_table->selectionModel(), &QItemSelectionModel::currentRowChanged, this, &HistoryPage::choose);
    connect(m_table, &QTableView::customContextMenuRequested, this, &HistoryPage::openMenu);

    connect(header, &QHeaderView::sortIndicatorChanged, this, [this] { m_newOrder = true; });
    connect(m_model, &QAbstractItemModel::rowsAboutToBeInserted, this, &HistoryPage::rememberView);
    connect(m_model, &QAbstractItemModel::modelAboutToBeReset, this, &HistoryPage::rememberView);
    connect(m_model, &QAbstractItemModel::rowsInserted, this, &HistoryPage::restoreView);
    connect(m_model, &QAbstractItemModel::modelReset, this, &HistoryPage::restoreView);
}

void HistoryPage::rememberView()
{
    const QScrollBar *bar = m_table->verticalScrollBar();
    m_atEnd = bar->maximum() > 0 && bar->value() == bar->maximum();
    m_top = bar->value() > 0 ? m_model->row(m_table->rowAt(0)).id : 0;
}

// Whoever looks at the end wants to see what comes, and everybody else what they were looking at.
void HistoryPage::restoreView()
{
    m_table->updateGeometries();
    const qint64 chosen = m_id ? m_core->position(m_id) : -1;
    if (chosen >= 0 && m_table->currentIndex().row() != chosen)
        m_table->setCurrentIndex(m_model->index(int(chosen), 0));
    const bool newestLast = m_model->filter().sortBy == SortBy::Id && !m_model->filter().descending;
    if (std::exchange(m_newOrder, false)) {
        if (chosen >= 0)
            m_table->scrollTo(m_model->index(int(chosen), 0), QTableView::PositionAtCenter);
        else
            m_table->scrollToTop();
    } else if (m_atEnd && newestLast) {
        m_table->scrollToBottom();
    } else if (const qint64 top = m_top ? m_core->position(m_top) : 0; top >= 0) {
        m_table->verticalScrollBar()->setValue(int(top));
    }
}

void HistoryPage::applyFilter()
{
    m_typing->stop();
    HistoryFilter filter;
    filter.text = m_text->text();
    filter.regex = m_regex->isChecked();
    filter.bodies = m_bodies->isChecked();
    filter.inScope = m_inScope->isChecked();
    filter.statuses = bitsOf(m_statuses);
    filter.mimes = bitsOf(m_mimes);
    const auto name = [](const QString &name, quint8 bits) { return bits ? u"%1 (%2)"_s.arg(name).arg(qPopulationCount(bits)) : name; };
    m_statuses->setText(name(tr("Status"), filter.statuses));
    m_mimes->setText(name(tr("MIME"), filter.mimes));
    m_newOrder = true;
    m_model->setFilter(filter);
}

void HistoryPage::clearFilter()
{
    {
        const QSignalBlocker text(m_text), inScope(m_inScope), regex(m_regex), bodies(m_bodies);
        m_text->clear();
        m_inScope->setChecked(false);
        m_regex->setChecked(false);
        m_bodies->setChecked(false);
        for (const QPushButton *button : {m_statuses, m_mimes}) {
            for (QAction *action : button->menu()->actions()) {
                const QSignalBlocker blocker(action);
                action->setChecked(false);
            }
        }
    }
    applyFilter();
}

void HistoryPage::showCount()
{
    const qint64 count = m_core->count(), total = m_core->total();
    m_count->setText(count == total ? QString::number(total) : tr("%1 of %2").arg(count).arg(total));
    const bool empty = count == 0;
    if (empty) {
        m_emptyText->setText(total > 0 ? tr("Nothing matches the filter.") : tr("Requests appear here. Open the browser to start."));
        m_emptyAction->setText(total > 0 ? tr("Clear filter") : tr("Open browser"));
    }
    m_stack->setCurrentIndex(empty ? 0 : 1);
}

QString HistoryPage::countText() const
{
    return m_count->text();
}

QString HistoryPage::problemText() const
{
    return m_problem->text();
}

QString HistoryPage::emptyText() const
{
    return m_stack->currentIndex() == 0 ? m_emptyText->text() : QString();
}

void HistoryPage::choose(const QModelIndex &index)
{
    if (!index.isValid())
        return;
    const quint64 id = m_model->row(index.row()).id;
    if (id == m_id)
        return;
    m_id = id;
    m_editedRequest = m_editedResponse = true;
    loadMessages();
}

void HistoryPage::loaded()
{
    if (--m_loading == 0 && std::exchange(m_again, false))
        m_reload->start();
}

void HistoryPage::loadMessages(bool again)
{
    m_reload->stop();
    if (!m_id)
        return;
    m_sameRow = again;
    m_again = false;
    m_loading = 2;
    m_shown = m_model->row(int(m_core->position(m_id)));
    m_requestLoad = m_core->loadMessage(m_id, false, m_editedRequest);
    m_responseLoad = m_core->loadMessage(m_id, true, m_editedResponse);
}

void HistoryPage::annotateCurrent(const QString &notes, int color)
{
    if (m_id)
        m_core->annotate(m_id, notes, color);
}

void HistoryPage::setMessageLayout(MessageLayout layout)
{
    m_layout = layout;
    if (layout == Tabs) {
        m_tabs->addTab(m_request, tr("Request"));
        m_tabs->addTab(m_response, tr("Response"));
    } else {
        m_messages->setOrientation(layout == Stacked ? Qt::Vertical : Qt::Horizontal);
        m_messages->addWidget(m_request);
        m_messages->addWidget(m_response);
    }
    m_request->show();
    m_response->show();
    m_tabs->setVisible(layout == Tabs);
    m_messages->setVisible(layout != Tabs);
}

void HistoryPage::openMenu(const QPoint &place)
{
    const QModelIndex index = m_table->indexAt(place);
    if (!index.isValid())
        return;
    const HistoryRow row = m_model->row(index.row());
    QMenu menu;
    // In the places where Burp has them, so that hands find them.
    menu.addAction(tr("Add to scope"), this, [this, row] { addToScope(row, true); });
    menu.addAction(tr("Exclude from scope"), this, [this, row] { addToScope(row, false); });
    menu.addSeparator();
    menu.addAction(tr("Send to Repeater") + u'\t' + tr("Ctrl+R"), this, &HistoryPage::sendToRepeater);
    for (const auto &[name, key] : {std::pair(tr("Send to Intruder"), tr("Ctrl+I")),
                                    std::pair(tr("Send to Comparer"), QString()), std::pair(tr("Send to Decoder"), QString())})
        menu.addAction(key.isEmpty() ? name : name + u'\t' + key)->setEnabled(false);
    menu.addSeparator();
    menu.addAction(tr("Add notes…"), this, &HistoryPage::editNotes);
    QMenu *colors = menu.addMenu(tr("Highlight"));
    const QStringList names{tr("None"), tr("Red"), tr("Orange"), tr("Yellow"), tr("Green"), tr("Cyan"), tr("Blue"), tr("Pink"), tr("Gray")};
    for (int i = 0; i < names.size(); ++i) {
        QAction *action = colors->addAction(names[i], this, [this, row, i] { m_core->annotate(row.id, row.notes, i); });
        if (i > 0) {
            QPixmap sample(15, 15);
            sample.fill(highlight(i));
            action->setIcon(sample);
        }
    }
    menu.addSeparator();
    menu.addAction(tr("Copy URL"), this, [row] { QGuiApplication::clipboard()->setText(row.url); });
    menu.addAction(tr("Copy as curl command (bash)"), this, [this, row] { QGuiApplication::clipboard()->setText(m_core->copyAsCurl(row.id)); });
    menu.exec(m_table->viewport()->mapToGlobal(place));
}

void HistoryPage::sendToRepeater()
{
    if (m_id)
        m_core->sendToRepeater(m_id, m_editedRequest);
}

void HistoryPage::addToScope(const HistoryRow &row, bool include)
{
    ScopeRule rule;
    rule.include = include;
    rule.text = row.url.left(row.url.indexOf(u'/', 8) + 1);
    QList<ScopeRule> rules = m_core->scope();
    // Excluding wins, so what was excluded before has to go to be in scope again.
    if (include)
        rules.removeIf([&](const ScopeRule &other) { return !other.include && !other.regex && other.text == rule.text; });
    if (!rules.contains(rule))
        rules << rule;
    m_core->setScope(rules);
}

void HistoryPage::editNotes()
{
    const HistoryRow row = m_model->row(m_table->currentIndex().row());
    bool fine = false;
    const QString notes = QInputDialog::getText(this, tr("Notes"), tr("Notes for request %1").arg(row.id), QLineEdit::Normal, row.notes, &fine);
    if (fine)
        m_core->annotate(row.id, notes, row.color);
}

#include "WebSocketsPage.h"

#include "CoreClient.h"
#include "DataTable.h"
#include "FrameModel.h"
#include "MessageEditor.h"
#include "MessagePane.h"
#include "Tokens.h"

#include <QHBoxLayout>
#include <QHeaderView>
#include <QLabel>
#include <QLineEdit>
#include <QPushButton>
#include <QSettings>
#include <QSplitter>
#include <QStackedWidget>
#include <QTimer>
#include <QVBoxLayout>

using namespace Qt::StringLiterals;

WebSocketsPage::WebSocketsPage(CoreClient *core, QWidget *parent)
    : QWidget(parent), m_core(core), m_model(new FrameModel(core, this)), m_table(new DataTable), m_message(new MessagePane(tr("Message"))),
      m_split(new QSplitter(Qt::Vertical)), m_stack(new QStackedWidget), m_text(new QLineEdit), m_inScope(new QPushButton(tr("In scope"))),
      m_count(new QLabel), m_empty(new QLabel), m_typing(new QTimer(this))
{
    m_message->editor()->setBodyOnly();
    m_text->setObjectName(u"filter"_s);
    m_text->setPlaceholderText(tr("Filter by words in messages and addresses"));
    m_text->setClearButtonEnabled(true);
    m_inScope->setObjectName(u"inScope"_s);
    m_inScope->setCheckable(true);
    auto *bar = new QHBoxLayout;
    bar->setContentsMargins(12, 7, 12, 7);
    bar->setSpacing(tokens().gap);
    bar->addWidget(m_text, 1);
    bar->addWidget(m_inScope);
    bar->addWidget(m_count);
    m_empty->setAlignment(Qt::AlignCenter);
    for (QLabel *label : {m_count, m_empty})
        label->setForegroundRole(QPalette::PlaceholderText);

    m_table->setModel(m_model);
    const QList<int> widths{58, 520, 110, 80, 84, 120, 90};
    for (int i = 0; i < widths.size(); ++i)
        m_table->setColumnWidth(i, widths[i]);
    m_table->horizontalHeader()->restoreState(QSettings().value(u"webSockets/columns"_s).toByteArray());
    m_table->horizontalHeader()->setStretchLastSection(true);
    m_stack->addWidget(m_empty);
    m_stack->addWidget(m_table);
    m_split->setChildrenCollapsible(false);
    m_split->addWidget(m_stack);
    m_split->addWidget(m_message);
    m_split->setStretchFactor(0, 2);
    m_split->setStretchFactor(1, 3);
    m_split->restoreState(QSettings().value(u"webSockets/split"_s).toByteArray());
    auto *all = new QVBoxLayout(this);
    all->setContentsMargins(0, 0, 0, 0);
    all->setSpacing(0);
    all->addLayout(bar);
    all->addWidget(m_split, 1);

    m_typing->setSingleShot(true);
    m_typing->setInterval(200);
    connect(m_text, &QLineEdit::textChanged, m_typing, qOverload<>(&QTimer::start));
    connect(m_typing, &QTimer::timeout, this, &WebSocketsPage::applyFilter);
    connect(m_inScope, &QPushButton::toggled, this, &WebSocketsPage::applyFilter);
    connect(m_table->selectionModel(), &QItemSelectionModel::currentRowChanged, this, &WebSocketsPage::choose);
    // Whoever looks at the end wants to see what comes.
    connect(m_model, &QAbstractItemModel::rowsAboutToBeInserted, this, [this] { m_atEnd = m_table->isAtEnd(); });
    connect(m_model, &QAbstractItemModel::rowsInserted, this, [this] {
        if (m_atEnd)
            m_table->scrollToBottom();
        showCount();
    });
    connect(m_model, &QAbstractItemModel::modelReset, this, &WebSocketsPage::showCount);
    connect(core, &CoreClient::messageReady, this, [this](quint64 request, bool, const MessageView &message) {
        if (request == m_load)
            m_message->setMessage(message);
    });
    connect(core, &CoreClient::projectChanged, this, [this] {
        m_id = m_load = 0;
        m_model->startAnew();
        m_message->clear();
    });
    showCount();
}

WebSocketsPage::~WebSocketsPage()
{
    QSettings settings;
    settings.setValue(u"webSockets/split"_s, m_split->saveState());
    settings.setValue(u"webSockets/columns"_s, m_table->horizontalHeader()->saveState());
}

QString WebSocketsPage::countText() const
{
    return m_count->text();
}

void WebSocketsPage::applyFilter()
{
    m_typing->stop();
    m_model->startAnew();
    m_core->filterFrames(m_text->text(), m_inScope->isChecked());
}

void WebSocketsPage::showCount()
{
    const int count = m_model->rowCount();
    const bool filtered = !m_text->text().trimmed().isEmpty() || m_inScope->isChecked();
    m_count->setText(QString::number(count));
    m_empty->setText(filtered ? tr("Nothing matches the filter.") : tr("Messages of WebSockets appear here."));
    m_stack->setCurrentIndex(count > 0 ? 1 : 0);
}

void WebSocketsPage::choose(const QModelIndex &index)
{
    const quint64 id = m_model->row(index.row()).id;
    if (!index.isValid() || id == m_id)
        return;
    m_id = id;
    m_load = m_core->loadFrame(id);
}

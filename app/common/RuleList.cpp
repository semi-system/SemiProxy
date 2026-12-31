#include "RuleList.h"

#include "Tokens.h"

#include <QHBoxLayout>
#include <QHeaderView>
#include <QLabel>
#include <QPushButton>
#include <QTableWidget>
#include <QVBoxLayout>

using namespace Qt::StringLiterals;

RuleList::RuleList(const QString &about, const QList<Column> &columns, bool ordered, QWidget *parent)
    : QWidget(parent), m_columns(columns), m_table(new QTableWidget), m_edit(new QPushButton(tr("Edit…"))),
      m_remove(new QPushButton(tr("Remove"))), m_up(new QPushButton(tr("Up"))), m_down(new QPushButton(tr("Down"))), m_buttons(new QHBoxLayout),
      m_problem(new QLabel)
{
    const Tokens &t = tokens();
    auto *text = new QLabel(about);
    text->setWordWrap(true);
    text->setForegroundRole(QPalette::PlaceholderText);
    text->setMaximumWidth(900);

    QStringList names;
    for (const Column &column : columns)
        names << column.name;
    m_table->setColumnCount(int(columns.size()));
    m_table->setHorizontalHeaderLabels(names);
    m_table->setSelectionBehavior(QTableWidget::SelectRows);
    m_table->setSelectionMode(QTableWidget::SingleSelection);
    m_table->setEditTriggers(QTableWidget::NoEditTriggers);
    m_table->setShowGrid(false);
    m_table->verticalHeader()->hide();
    m_table->verticalHeader()->setSectionResizeMode(QHeaderView::Fixed);
    m_table->verticalHeader()->setMinimumSectionSize(t.controlHeight);
    m_table->verticalHeader()->setDefaultSectionSize(t.controlHeight);
    m_table->horizontalHeader()->setHighlightSections(false);
    m_table->horizontalHeader()->setDefaultAlignment(Qt::AlignLeft | Qt::AlignVCenter);
    for (int column = 0; column < columns.size(); ++column) {
        if (columns[column].width)
            m_table->setColumnWidth(column, columns[column].width);
        else
            m_table->horizontalHeader()->setSectionResizeMode(column, QHeaderView::Stretch);
    }

    auto *add = new QPushButton(tr("Add…"));
    add->setObjectName(u"add"_s);
    add->setProperty("primary", true);
    m_buttons->setSpacing(t.gap);
    for (QPushButton *button : {add, m_edit, m_remove, m_up, m_down})
        m_buttons->addWidget(button);
    m_up->setVisible(ordered);
    m_down->setVisible(ordered);
    m_buttons->addWidget(m_problem, 1);
    m_problem->setTextFormat(Qt::PlainText);
    const auto recolor = [this] {
        QPalette palette;
        palette.setColor(QPalette::WindowText, tokens().s5);
        m_problem->setPalette(palette);
    };
    recolor();
    connect(themeNotifier(), &ThemeNotifier::changed, this, recolor);

    auto *all = new QVBoxLayout(this);
    all->setContentsMargins(16, 14, 16, 14);
    all->setSpacing(12);
    all->addWidget(text);
    all->addLayout(m_buttons);
    all->addWidget(m_table, 1);

    connect(add, &QPushButton::clicked, this, &RuleList::addWanted);
    const auto edit = [this] {
        if (current() >= 0)
            emit editWanted(current());
    };
    connect(m_edit, &QPushButton::clicked, this, edit);
    connect(m_table, &QTableWidget::cellDoubleClicked, this, edit);
    connect(m_remove, &QPushButton::clicked, this, [this] { emit removeWanted(current()); });
    const auto move = [this](int by) {
        const int to = current() + by;
        emit moveWanted(current(), to);
        setCurrent(to);
    };
    connect(m_up, &QPushButton::clicked, this, [move] { move(-1); });
    connect(m_down, &QPushButton::clicked, this, [move] { move(1); });
    connect(m_table, &QTableWidget::itemSelectionChanged, this, &RuleList::updateButtons);
    connect(m_table, &QTableWidget::itemChanged, this, [this](const QTableWidgetItem *item) {
        if (item->column() == 0)
            emit toggled(item->row(), item->checkState() == Qt::Checked);
    });
    updateButtons();
}

int RuleList::current() const
{
    return m_table->currentRow() < m_table->rowCount() ? m_table->currentRow() : -1;
}

void RuleList::setCurrent(int row)
{
    m_table->setCurrentCell(row, 0);
}

void RuleList::addOption(QWidget *widget)
{
    m_buttons->addWidget(widget);
}

QString RuleList::problemText() const
{
    return m_problem->text();
}

void RuleList::updateButtons()
{
    const int row = current();
    m_edit->setEnabled(row >= 0);
    m_remove->setEnabled(row >= 0);
    m_up->setEnabled(row > 0);
    m_down->setEnabled(row >= 0 && row + 1 < m_table->rowCount());
}

void RuleList::setRows(const QList<Row> &rows)
{
    {
        const QSignalBlocker quiet(m_table);
        m_problem->clear();
        m_table->setRowCount(int(rows.size()));
        for (int at = 0; at < rows.size(); ++at) {
            const Row &row = rows[at];
            const bool wrong = row.enabled && !row.problem.isEmpty();
            for (int column = 0; column < m_columns.size(); ++column) {
                auto *item = new QTableWidgetItem(row.cells.value(column));
                if (column == 0) {
                    item->setFlags(item->flags() | Qt::ItemIsUserCheckable);
                    item->setCheckState(row.enabled ? Qt::Checked : Qt::Unchecked);
                }
                if (m_columns[column].mono)
                    item->setFont(tokens().mono);
                if (wrong && m_columns[column].mono)
                    item->setForeground(tokens().s5);
                m_table->setItem(at, column, item);
            }
            if (wrong && m_problem->text().isEmpty())
                m_problem->setText(tr("Rule %1 does nothing: %2").arg(at + 1).arg(row.problem));
        }
    }
    updateButtons();
}

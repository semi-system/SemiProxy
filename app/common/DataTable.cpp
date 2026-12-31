#include "DataTable.h"

#include "Tokens.h"

#include <QHeaderView>
#include <QScrollBar>
#include <QStyledItemDelegate>

namespace {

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

} // namespace

void dress(QTableView *table, int rowHeight)
{
    table->setSelectionBehavior(QTableView::SelectRows);
    table->setSelectionMode(QTableView::SingleSelection);
    table->setEditTriggers(QTableView::NoEditTriggers);
    table->setShowGrid(false);
    table->setWordWrap(false);
    table->verticalHeader()->hide();
    table->verticalHeader()->setSectionResizeMode(QHeaderView::Fixed);
    table->verticalHeader()->setMinimumSectionSize(rowHeight);
    table->verticalHeader()->setDefaultSectionSize(rowHeight);
    table->horizontalHeader()->setHighlightSections(false);
    table->horizontalHeader()->setDefaultAlignment(Qt::AlignLeft | Qt::AlignVCenter);
}

DataTable::DataTable(QWidget *parent) : QTableView(parent)
{
    dress(this, tokens().rowHeight);
    setItemDelegate(new RowDelegate(this));
    setTabKeyNavigation(false);
    setHorizontalScrollMode(ScrollPerPixel);
    setContextMenuPolicy(Qt::CustomContextMenu);
    horizontalHeader()->setSectionsMovable(true);
    horizontalHeader()->setMinimumSectionSize(36);
}

int DataTable::topRow() const
{
    return verticalScrollBar()->value() > 0 ? rowAt(0) : -1;
}

bool DataTable::isAtEnd() const
{
    const QScrollBar *bar = verticalScrollBar();
    return bar->maximum() > 0 && bar->value() == bar->maximum();
}

void DataTable::scrollToTopRow(int row)
{
    updateGeometries(); // It would only know later how many rows there are now.
    verticalScrollBar()->setValue(row);
}

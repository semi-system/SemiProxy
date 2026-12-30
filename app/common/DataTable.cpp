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

DataTable::DataTable(QWidget *parent) : QTableView(parent)
{
    setItemDelegate(new RowDelegate(this));
    setSelectionBehavior(SelectRows);
    setSelectionMode(SingleSelection);
    setShowGrid(false);
    setWordWrap(false);
    setTabKeyNavigation(false);
    setHorizontalScrollMode(ScrollPerPixel);
    setContextMenuPolicy(Qt::CustomContextMenu);
    verticalHeader()->hide();
    verticalHeader()->setSectionResizeMode(QHeaderView::Fixed);
    verticalHeader()->setMinimumSectionSize(tokens().rowHeight);
    verticalHeader()->setDefaultSectionSize(tokens().rowHeight);
    horizontalHeader()->setHighlightSections(false);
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

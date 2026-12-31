#pragma once

#include <QTableView>

// The look that all tables have.
void dress(QTableView *table, int rowHeight);

// A table of many rows, as the history and the results of an attack are.
class DataTable : public QTableView
{
    Q_OBJECT

public:
    explicit DataTable(QWidget *parent = nullptr);

    // The first row that can be seen, or -1 at the very top, where one wants to stay.
    int topRow() const;
    bool isAtEnd() const;
    void scrollToTopRow(int row);
};

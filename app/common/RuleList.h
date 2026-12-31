#pragma once

#include <QWidget>

class QHBoxLayout;
class QLabel;
class QPushButton;
class QTableWidget;

// A table of rules that can be switched on and off, with the buttons that change them. Who uses it has the rules.
class RuleList : public QWidget
{
    Q_OBJECT

public:
    struct Column
    {
        QString name;
        int width = 0; // the rest if 0
        bool mono = false;
    };
    struct Row
    {
        bool enabled = true;
        QStringList cells;
        QString problem; // why it does nothing
    };

    // The order can be changed if it means something.
    RuleList(const QString &about, const QList<Column> &columns, bool ordered, QWidget *parent = nullptr);

    void setRows(const QList<Row> &rows);
    void setCurrent(int row);
    void addOption(QWidget *widget); // above the table
    QString problemText() const;

signals:
    void addWanted();
    void editWanted(int row);
    void removeWanted(int row);
    void moveWanted(int from, int to);
    void toggled(int row, bool on);

private:
    void updateButtons();
    int current() const;

    QList<Column> m_columns;
    QTableWidget *m_table;
    QPushButton *m_edit, *m_remove, *m_up, *m_down;
    QHBoxLayout *m_buttons;
    QLabel *m_problem;
};

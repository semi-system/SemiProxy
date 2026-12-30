#pragma once

#include <QByteArray>
#include <QPointer>
#include <QWidget>

class CompareWindow;
class CoreClient;
class QLabel;
class QPushButton;
class QTableWidget;

// Things to compare. Two of them are chosen, one in each list.
class ComparerPage : public QWidget
{
    Q_OBJECT

public:
    explicit ComparerPage(CoreClient *core, QWidget *parent = nullptr);
    ~ComparerPage() override;

    void add(const QByteArray &bytes);
    int count() const { return int(m_items.size()); }
    CompareWindow *compare(bool words);
    void closeWindows();

private:
    void remove();
    void show();
    void updateButtons();
    void load();

    struct Item
    {
        int number;
        QByteArray bytes;
    };

    CoreClient *m_core;
    QList<Item> m_items;
    QList<QPointer<CompareWindow>> m_windows;
    int m_next = 1;
    QTableWidget *m_first, *m_second;
    QTableWidget *m_used; // where something was chosen last
    QPushButton *m_remove, *m_clear, *m_words, *m_bytes;
    QLabel *m_problem;
};

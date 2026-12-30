#pragma once

#include "Types.h"

#include <QSet>
#include <QWidget>

class CoreClient;
class HistoryModel;
class MessagePane;
class QLabel;
class QLineEdit;
class QMenu;
class QPushButton;
class QSplitter;
class QStackedWidget;
class DataTable;
class QTabWidget;
class QTimer;

// Everything that went through the proxy, and the two messages of the chosen row.
class HistoryPage : public QWidget
{
    Q_OBJECT

public:
    enum MessageLayout { SideBySide, Stacked, Tabs };

    explicit HistoryPage(CoreClient *core, RowTable table = RowTable::History, QWidget *parent = nullptr);
    ~HistoryPage() override;

    quint64 currentId() const { return m_id; } // 0 without a selection
    void addToScope(const HistoryRow &row, bool include);
    // Shows only what is at this address and below it, whatever the filter says.
    void setUnder(const QString &url);
    void sendToRepeater();
    void sendToIntruder();
    void sendToComparer(quint64 id, bool response);
    void annotateCurrent(const QString &notes, int color);

    MessageLayout messageLayout() const { return m_layout; }
    void setMessageLayout(MessageLayout layout);

    QString countText() const;
    QString problemText() const;
    // What stands there in place of the table, or nothing.
    QString emptyText() const;

signals:
    void browserWanted();

private:
    void makeBar();
    void makeTable();
    void applyFilter();
    void clearFilter();
    void showCount();
    qint64 position(quint64 id) const;
    QString setting(const char *name) const;
    void rememberView();
    void restoreView();
    void choose(const QModelIndex &index);
    void loadMessages(bool again = false);
    void loaded();
    void openMenu(const QPoint &place);
    void editNotes();

    CoreClient *m_core;
    const RowTable m_rows;
    HistoryModel *m_model;
    DataTable *m_table;
    MessagePane *m_request, *m_response;
    QSplitter *m_split, *m_messages;
    QTabWidget *m_tabs;
    QStackedWidget *m_stack;
    QWidget *m_bar;
    QLineEdit *m_text;
    QPushButton *m_inScope, *m_regex, *m_bodies, *m_statuses, *m_mimes, *m_emptyAction;
    QLabel *m_count, *m_problem, *m_emptyText;
    QTimer *m_typing, *m_reload;
    MessageLayout m_layout = SideBySide;
    QString m_under;
    quint64 m_id = 0;
    quint64 m_top = 0;       // the first row that can be seen, while the rows change
    bool m_atEnd = false;
    bool m_newOrder = false; // the user has asked for other rows or another order
    QSet<quint64> m_toComparer;
    quint64 m_requestLoad = 0, m_responseLoad = 0;
    bool m_editedRequest = true, m_editedResponse = true; // which version is shown, if there are two
    HistoryRow m_shown;       // the row as it was when its messages were loaded
    int m_loading = 0;        // how many of them are on their way
    bool m_again = false;     // it has changed meanwhile
    bool m_sameRow = false;   // they belong to the row that was shown before
};

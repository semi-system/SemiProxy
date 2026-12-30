#pragma once

#include "Types.h"

#include <QHash>
#include <QSet>
#include <QWidget>

class CoreClient;
class MessagePane;
class QLabel;
class QPushButton;
class QStackedWidget;
class QTableWidget;

// Messages that wait until somebody has looked at them.
class InterceptPage : public QWidget
{
    Q_OBJECT

public:
    explicit InterceptPage(CoreClient *core, QWidget *parent = nullptr);

    void setRules(const InterceptRules &rules); // and remembers them, but not whether it is on
    void toggle();
    // What stands there in place of the queue, or nothing.
    QString emptyText() const;

signals:
    void browserWanted();

private:
    void showQueue();
    void showState();
    void choose(quint64 id);
    void chooseNext();
    void forward();
    void drop();
    void forwardEdits();
    void sendTo(bool intruder); // or else to the Repeater

    CoreClient *m_core;
    QPushButton *m_forward, *m_drop, *m_toggle, *m_all, *m_rules, *m_emptyAction;
    QStackedWidget *m_stack;
    QTableWidget *m_queue;
    MessagePane *m_pane;
    QLabel *m_emptyText;
    quint64 m_id = 0;                    // the message in the editor
    QByteArray m_original;               // as it came
    QHash<quint64, QByteArray> m_drafts; // what was typed into others
    QSet<quint64> m_answered;            // the core has not told yet that they are gone
    QSet<quint64> m_wantResponse;
};

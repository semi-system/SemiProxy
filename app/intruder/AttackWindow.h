#pragma once

#include "Types.h"

#include <QWidget>

class CoreClient;
class DataTable;
class MessagePane;
class QLabel;
class QLineEdit;
class QProgressBar;
class QPushButton;
class ResultModel;

// The results of one attack while it is running and afterwards.
class AttackWindow : public QWidget
{
    Q_OBJECT

public:
    AttackWindow(CoreClient *core, quint64 id, QWidget *parent);

    quint64 id() const { return m_id; }
    QString statusText() const;

protected:
    void closeEvent(QCloseEvent *event) override;

private:
    void showState();
    void refresh();
    void choose(const QModelIndex &index);
    void openMenu(const QPoint &place);
    void sendToRepeater();
    void sendToIntruder();
    Target target() const;

    CoreClient *m_core;
    quint64 m_id;
    ResultModel *m_model;
    DataTable *m_table;
    MessagePane *m_request, *m_response;
    QLabel *m_status;
    QProgressBar *m_progress;
    QPushButton *m_pause, *m_stop;
    QLineEdit *m_text;
    qint64 m_number = -1; // the result that is shown
    bool m_refreshing = false;
    quint64 m_requestLoad = 0, m_responseLoad = 0;
};

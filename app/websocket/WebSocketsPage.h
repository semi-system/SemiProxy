#pragma once

#include <QWidget>

class CoreClient;
class DataTable;
class FrameModel;
class MessagePane;
class QLabel;
class QLineEdit;
class QPushButton;
class QSplitter;
class QStackedWidget;
class QTimer;

// Everything that was said on WebSockets.
class WebSocketsPage : public QWidget
{
    Q_OBJECT

public:
    explicit WebSocketsPage(CoreClient *core, QWidget *parent = nullptr);
    ~WebSocketsPage() override;

    QString countText() const;

private:
    void applyFilter();
    void choose(const QModelIndex &index);
    void showCount();

    CoreClient *m_core;
    FrameModel *m_model;
    DataTable *m_table;
    MessagePane *m_message;
    QSplitter *m_split;
    QStackedWidget *m_stack;
    QLineEdit *m_text;
    QPushButton *m_inScope;
    QLabel *m_count, *m_empty;
    QTimer *m_typing;
    quint64 m_id = 0, m_load = 0;
    bool m_atEnd = false;
};

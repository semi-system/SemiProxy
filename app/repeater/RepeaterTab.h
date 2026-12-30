#pragma once

#include "Types.h"

#include <QWidget>

#include <optional>

class CoreClient;
class MessagePane;
class QLabel;
class QPushButton;
class QSplitter;
class QTimer;

// One request that is sent again and again, with everything that was sent before.
class RepeaterTab : public QWidget
{
    Q_OBJECT

public:
    RepeaterTab(CoreClient *core, const RepeaterRequest &request, QWidget *parent = nullptr);

    quint64 id() const { return m_id; }
    const Target &target() const { return m_target; }
    void setTarget(const Target &target);
    void setOptions(const SendOptions &options) { m_options = options; }
    void setName(const QString &name);

    MessagePane *requestPane() const { return m_request; }
    MessagePane *responsePane() const { return m_response; }
    QString statusText() const;
    int entryCount() const { return int(m_entries.size()); }

    void send();
    void cancel();
    void done(quint64 entry);
    void save(); // what was typed, without waiting

private:
    void go(int place);
    void showButtons();
    bool editTarget();

    CoreClient *m_core;
    quint64 m_id;
    QString m_name;
    Target m_target;
    SendOptions m_options;
    MessagePane *m_request, *m_response;
    QPushButton *m_send, *m_cancel, *m_back, *m_forth, *m_targetButton;
    QLabel *m_status;
    QTimer *m_saving;
    QList<quint64> m_entries;
    int m_at = -1;                     // the entry that is shown
    std::optional<QByteArray> m_draft; // what was typed and not sent before going back
    QByteArray m_shown;                // the request as it was before anything was typed
    QByteArray m_sent;                 // what is waited for
    bool m_sending = false;
    bool m_unsaved = false;
    quint64 m_requestLoad = 0, m_responseLoad = 0;
};

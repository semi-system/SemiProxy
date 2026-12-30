#pragma once

#include "Types.h"

#include <QJsonArray>
#include <QWidget>

class CoreClient;
class MessagePane;
class PayloadPanel;
class QCheckBox;
class QComboBox;
class QLabel;
class QPlainTextEdit;
class QPushButton;
class QSpinBox;
class QTimer;

// Everything about an attack before it starts.
class IntruderTab : public QWidget
{
    Q_OBJECT

public:
    IntruderTab(CoreClient *core, const IntruderRequest &request, QWidget *parent = nullptr);

    quint64 id() const { return m_id; }
    void setName(const QString &name);
    QJsonObject config() const;
    MessagePane *requestPane() const { return m_request; }
    PayloadPanel *payloads() const { return m_payloads; }
    void chooseSet(int set);
    QString infoText() const; // how many requests there will be, or why it cannot start
    void start();
    void save();

signals:
    void started(quint64 attack);

private:
    QWidget *makeSettings();
    void load(const QJsonObject &config);
    void setTarget(const Target &target);
    void changed();
    void check();
    void mark(const QByteArray &request);
    void markSelection();
    int positions() const;

    CoreClient *m_core;
    quint64 m_id;
    QString m_name;
    Target m_target;
    MessagePane *m_request;
    QComboBox *m_kind, *m_set, *m_redirects;
    PayloadPanel *m_payloads;
    QPushButton *m_start, *m_targetButton;
    QLabel *m_info;
    QSpinBox *m_connections, *m_delay, *m_jitter, *m_retries, *m_timeout;
    QCheckBox *m_updateLength, *m_closeConnection, *m_matchRegex;
    QPlainTextEdit *m_matches, *m_extracts;
    QTimer *m_later;
    QList<QJsonObject> m_sets; // the one that is shown is in the panel
    int m_shownSet = 0;
    bool m_unsaved = false;
    bool m_loading = false;
};

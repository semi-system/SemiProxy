#pragma once

#include "AppSettings.h"

#include <QDialog>

class CoreClient;
class QCheckBox;
class QComboBox;
class QDialogButtonBox;
class QLineEdit;
class QPlainTextEdit;
class QSpinBox;
class QVBoxLayout;

class SettingsDialog : public QDialog
{
    Q_OBJECT

public:
    SettingsDialog(const CoreClient *core, const AppSettings &settings, QWidget *parent = nullptr);

    AppSettings settings() const;
    void accept() override;

private:
    void addListener(const QString &address, int port);
    void exportCertificate();
    void makeAiSection(QVBoxLayout *all);

    const CoreClient *m_core;
    AppSettings m_settings;
    QStringList m_accepted; // listeners that were saved before, and need no question any more
    QVBoxLayout *m_listeners;
    QPlainTextEdit *m_passthrough;
    QComboBox *m_browser;
    QSpinBox *m_bodyLimit;
    QCheckBox *m_http2;
    QComboBox *m_upstreamKind;
    QLineEdit *m_upstreamHost, *m_upstreamUser, *m_upstreamPassword, *m_upstreamExcept;
    QSpinBox *m_upstreamPort;
    QDialogButtonBox *m_buttons;
    QCheckBox *m_ai, *m_aiHide;
    QComboBox *m_aiRights;
    QSpinBox *m_aiPort;
    QString m_aiToken;
};

#pragma once

#include "AppSettings.h"

#include <QDialog>

class CoreClient;
class QComboBox;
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

    const CoreClient *m_core;
    AppSettings m_settings;
    QStringList m_accepted; // listeners that were saved before, and need no question any more
    QVBoxLayout *m_listeners;
    QPlainTextEdit *m_passthrough;
    QComboBox *m_browser;
    QSpinBox *m_bodyLimit;
};

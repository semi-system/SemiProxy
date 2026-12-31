#pragma once

#include "Types.h"

#include <QDialog>

class QCheckBox;
class QLineEdit;
class QPushButton;
class QSpinBox;

// Where a request goes. A whole address can be pasted for the host.
class TargetDialog : public QDialog
{
    Q_OBJECT

public:
    explicit TargetDialog(const Target &target, QWidget *parent = nullptr);

    Target target() const;
    void setHostText(const QString &text);
    bool isComplete() const;

private:
    void check();

    QLineEdit *m_host, *m_sni;
    QSpinBox *m_port;
    QCheckBox *m_tls, *m_otherSni;
    QPushButton *m_save;
};

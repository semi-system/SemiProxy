#include "TargetDialog.h"

#include "Tokens.h"

#include <QCheckBox>
#include <QDialogButtonBox>
#include <QFormLayout>
#include <QLineEdit>
#include <QPushButton>
#include <QSpinBox>
#include <QUrl>

using namespace Qt::StringLiterals;

TargetDialog::TargetDialog(const Target &target, QWidget *parent)
    : QDialog(parent), m_host(new QLineEdit(target.host)), m_sni(new QLineEdit(target.sni)), m_port(new QSpinBox),
      m_tls(new QCheckBox(tr("Use HTTPS"))), m_otherSni(new QCheckBox(tr("Name another host in the TLS handshake (SNI)")))
{
    setWindowTitle(tr("Target"));
    setMinimumWidth(460);
    m_port->setRange(1, 65535);
    m_port->setValue(target.port);
    m_port->setGroupSeparatorShown(false);
    m_tls->setChecked(target.tls);
    m_otherSni->setChecked(target.otherSni);
    m_sni->setPlaceholderText(tr("Empty to name none"));

    auto *form = new QFormLayout(this);
    form->setContentsMargins(20, 18, 20, 14);
    form->setVerticalSpacing(10);
    form->addRow(tr("Host"), m_host);
    form->addRow(tr("Port"), m_port);
    form->addRow(QString(), m_tls);
    form->addRow(QString(), m_otherSni);
    form->addRow(QString(), m_sni);
    auto *buttons = new QDialogButtonBox(QDialogButtonBox::Ok | QDialogButtonBox::Cancel);
    m_save = buttons->button(QDialogButtonBox::Ok);
    m_save->setProperty("primary", true);
    form->addRow(buttons);
    connect(buttons, &QDialogButtonBox::accepted, this, &QDialog::accept);
    connect(buttons, &QDialogButtonBox::rejected, this, &QDialog::reject);

    connect(m_tls, &QCheckBox::toggled, this, [this](bool tls) {
        // The usual port follows, and any other was meant.
        if (m_port->value() == (tls ? 80 : 443))
            m_port->setValue(tls ? 443 : 80);
        check();
    });
    connect(m_otherSni, &QCheckBox::toggled, this, &TargetDialog::check);
    connect(m_host, &QLineEdit::textEdited, this, [this](const QString &text) {
        if (text.contains(u"://"_s))
            setHostText(text);
        check();
    });
    check();
}

void TargetDialog::setHostText(const QString &text)
{
    if (const QUrl url(text.trimmed()); text.contains(u"://"_s) && !url.host().isEmpty()) {
        const bool tls = url.scheme() != u"http"_s;
        m_tls->setChecked(tls);
        m_port->setValue(url.port(tls ? 443 : 80));
        m_host->setText(url.host());
    } else {
        m_host->setText(text);
    }
    check();
}

Target TargetDialog::target() const
{
    QString host = m_host->text().trimmed();
    if (host.startsWith(u'[') && host.endsWith(u']'))
        host = host.mid(1, host.size() - 2);
    quint16 port = quint16(m_port->value());
    // With one colon it is a host and its port, and with more an address.
    if (const QStringList parts = host.split(u':'); parts.size() == 2) {
        bool fine = false;
        if (const quint16 given = parts[1].toUShort(&fine); fine && given > 0) {
            host = parts[0];
            port = given;
        }
    }
    return {host, port, m_tls->isChecked(), m_tls->isChecked() && m_otherSni->isChecked(), m_sni->text().trimmed()};
}

bool TargetDialog::isComplete() const
{
    const QString host = target().host;
    return !host.isEmpty() && !host.contains(u' ') && !host.contains(u'/') && host.count(u':') != 1;
}

void TargetDialog::check()
{
    m_otherSni->setEnabled(m_tls->isChecked());
    m_sni->setEnabled(m_tls->isChecked() && m_otherSni->isChecked());
    m_save->setEnabled(isComplete());
}

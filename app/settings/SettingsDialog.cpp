#include "SettingsDialog.h"

#include "CoreClient.h"
#include "Tokens.h"

#include <QComboBox>
#include <QDialogButtonBox>
#include <QFileDialog>
#include <QHBoxLayout>
#include <QHostAddress>
#include <QLabel>
#include <QMessageBox>
#include <QPlainTextEdit>
#include <QPushButton>
#include <QScrollArea>
#include <QSpinBox>
#include <QStandardPaths>
#include <QVBoxLayout>

using namespace Qt::StringLiterals;

static QLabel *plain(const QString &text)
{
    auto *label = new QLabel(text);
    label->setWordWrap(true);
    label->setForegroundRole(QPalette::PlaceholderText);
    return label;
}

SettingsDialog::SettingsDialog(const CoreClient *core, const AppSettings &settings, QWidget *parent)
    : QDialog(parent), m_core(core), m_settings(settings), m_accepted(AppSettings::load().listeners), m_listeners(new QVBoxLayout), m_passthrough(new QPlainTextEdit),
      m_browser(new QComboBox), m_bodyLimit(new QSpinBox)
{
    setWindowTitle(tr("Settings"));
    resize(620, 660);
    const Tokens &t = tokens();

    auto *content = new QWidget;
    auto *all = new QVBoxLayout(content);
    all->setContentsMargins(20, 16, 20, 16);
    all->setSpacing(t.gap);
    const auto section = [&](const QString &title, const QString &text) {
        auto *name = new QLabel(title);
        QFont bold = t.ui;
        bold.setPixelSize(15);
        bold.setWeight(QFont::DemiBold);
        name->setFont(bold);
        if (all->count() > 0)
            all->addSpacing(18);
        all->addWidget(name);
        all->addWidget(plain(text));
    };

    section(tr("Proxy listeners"), tr("Where browsers and other programs reach the proxy."));
    all->addLayout(m_listeners);
    for (const QString &listener : settings.listeners) {
        const qsizetype colon = listener.lastIndexOf(u':');
        addListener(listener.left(colon).remove(u'[').remove(u']'), listener.mid(colon + 1).toInt());
    }
    auto *add = new QPushButton(tr("Add listener"));
    connect(add, &QPushButton::clicked, this, [this] { addListener(u"127.0.0.1"_s, 8081); });
    all->addWidget(add, 0, Qt::AlignLeft);

    section(tr("Certificate"), tr("Open browser needs no setup. For other browsers and devices, export the certificate and trust it there. "
                                  "Its private key never leaves this computer."));
    auto *certificate = new QPushButton(tr("Export certificate…"));
    connect(certificate, &QPushButton::clicked, this, &SettingsDialog::exportCertificate);
    all->addWidget(certificate, 0, Qt::AlignLeft);

    section(tr("Browser"), tr("Opened with its own profile, apart from the one that you use every day."));
    m_browser->addItem(tr("Automatic"), QString());
    for (const Browser &browser : CoreClient::findBrowsers())
        m_browser->addItem(u"%1 (%2)"_s.arg(browser.name, browser.path), browser.path);
    if (m_browser->findData(settings.browser) < 0)
        m_browser->addItem(settings.browser, settings.browser);
    m_browser->setCurrentIndex(m_browser->findData(settings.browser));
    m_browser->setSizeAdjustPolicy(QComboBox::AdjustToMinimumContentsLengthWithIcon);
    auto *choose = new QPushButton(tr("Choose…"));
    connect(choose, &QPushButton::clicked, this, [this] {
        const QString path = QFileDialog::getOpenFileName(this, tr("Choose a browser"));
        if (path.isEmpty())
            return;
        m_browser->addItem(path, path);
        m_browser->setCurrentIndex(m_browser->count() - 1);
    });
    auto *browser = new QHBoxLayout;
    browser->addWidget(m_browser, 1);
    browser->addWidget(choose);
    all->addLayout(browser);

    section(tr("TLS pass through"), tr("Connections to these hosts are not opened and not recorded. One host in a line; *.example.com means everything below it."));
    m_passthrough->setPlainText(settings.passthrough.join(u'\n'));
    m_passthrough->setFont(t.mono);
    m_passthrough->setFixedHeight(90);
    all->addWidget(m_passthrough);

    section(tr("Storage"), tr("Longer bodies are passed on completely, but only their start is kept in the project."));
    m_bodyLimit->setRange(1, 900);
    m_bodyLimit->setSuffix(tr(" MB for each body"));
    m_bodyLimit->setValue(settings.bodyLimitMb);
    all->addWidget(m_bodyLimit, 0, Qt::AlignLeft);
    all->addStretch();

    auto *area = new QScrollArea;
    area->setWidget(content);
    area->setWidgetResizable(true);
    area->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    auto *buttons = new QDialogButtonBox(QDialogButtonBox::Save | QDialogButtonBox::Cancel);
    buttons->button(QDialogButtonBox::Save)->setProperty("primary", true);
    buttons->setContentsMargins(20, 10, 20, 12);
    connect(buttons, &QDialogButtonBox::accepted, this, &SettingsDialog::accept);
    connect(buttons, &QDialogButtonBox::rejected, this, &SettingsDialog::reject);
    auto *outside = new QVBoxLayout(this);
    outside->setContentsMargins(0, 0, 0, 0);
    outside->setSpacing(0);
    outside->addWidget(area, 1);
    outside->addWidget(buttons);
}

void SettingsDialog::addListener(const QString &address, int port)
{
    auto *line = new QWidget;
    auto *row = new QHBoxLayout(line);
    row->setContentsMargins(0, 0, 0, 0);
    auto *where = new QComboBox;
    where->addItem(tr("This computer only (127.0.0.1)"), u"127.0.0.1"_s);
    where->addItem(tr("All addresses (0.0.0.0)"), u"0.0.0.0"_s);
    if (where->findData(address) < 0)
        where->addItem(address, address);
    where->setCurrentIndex(where->findData(address));
    auto *number = new QSpinBox;
    number->setRange(0, 65535);
    number->setValue(port);
    number->setPrefix(tr("Port "));
    number->setGroupSeparatorShown(false);
    auto *remove = new QPushButton(tr("Remove"));
    remove->setProperty("flat", true);
    connect(remove, &QPushButton::clicked, line, [line] {
        line->hide(); // It still counts until it is gone.
        line->deleteLater();
    });
    row->addWidget(where, 1);
    row->addWidget(number);
    row->addWidget(remove);
    m_listeners->addWidget(line);
}

AppSettings SettingsDialog::settings() const
{
    AppSettings settings = m_settings;
    settings.listeners.clear();
    for (int i = 0; i < m_listeners->count(); ++i) {
        const QWidget *line = m_listeners->itemAt(i)->widget();
        if (!line || line->isHidden())
            continue;
        const QString address = line->findChild<QComboBox *>()->currentData().toString();
        const QString host = address.contains(u':') ? u"[%1]"_s.arg(address) : address;
        settings.listeners << u"%1:%2"_s.arg(host).arg(line->findChild<QSpinBox *>()->value());
    }
    settings.listeners.removeDuplicates();
    settings.passthrough.clear();
    for (const QString &line : m_passthrough->toPlainText().split(u'\n')) {
        if (const QString host = line.trimmed(); !host.isEmpty())
            settings.passthrough << host;
    }
    settings.browser = m_browser->currentData().toString();
    settings.bodyLimitMb = m_bodyLimit->value();
    return settings;
}

void SettingsDialog::accept()
{
    QStringList open;
    for (const QString &listener : settings().listeners) {
        const QString address = listener.left(listener.lastIndexOf(u':')).remove(u'[').remove(u']');
        if (!QHostAddress(address).isLoopback() && !m_accepted.contains(listener))
            open << listener;
    }
    if (!open.isEmpty()) {
        QMessageBox box(QMessageBox::Warning, tr("Settings"), tr("Let other computers use the proxy?"), QMessageBox::Cancel, this);
        box.setInformativeText(tr("On %1, other computers in the network can send requests through SemiProxy, and they will be in your project.")
                                   .arg(open.join(u", "_s)));
        box.addButton(tr("Listen anyway"), QMessageBox::AcceptRole);
        if (box.exec() == QMessageBox::Cancel)
            return;
    }
    QDialog::accept();
}

void SettingsDialog::exportCertificate()
{
    const QString folder = QStandardPaths::writableLocation(QStandardPaths::DocumentsLocation);
    const QString path = QFileDialog::getSaveFileName(this, tr("Export certificate"), folder + u"/semiproxy-ca.der"_s,
                                                      tr("DER, for Windows, Android and iOS (*.der *.cer *.crt);;PEM, for Linux and programs (*.pem)"));
    if (path.isEmpty())
        return;
    if (const QString error = m_core->exportCertificate(path); !error.isEmpty())
        QMessageBox::warning(this, tr("Export certificate"), tr("The certificate was not written.\n\n%1").arg(error));
}

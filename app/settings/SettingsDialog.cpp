#include "SettingsDialog.h"

#include "CoreClient.h"
#include "Tokens.h"

#include <QCheckBox>
#include <QClipboard>
#include <QComboBox>
#include <QCoreApplication>
#include <QDialogButtonBox>
#include <QDir>
#include <QFileDialog>
#include <QFormLayout>
#include <QGuiApplication>
#include <QHBoxLayout>
#include <QHostAddress>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QLabel>
#include <QLineEdit>
#include <QMenu>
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
      m_browser(new QComboBox), m_bodyLimit(new QSpinBox), m_http2(new QCheckBox(tr("Speak HTTP/2 with servers that can"))),
      m_upstreamKind(new QComboBox), m_upstreamHost(new QLineEdit), m_upstreamUser(new QLineEdit), m_upstreamPassword(new QLineEdit),
      m_upstreamExcept(new QLineEdit), m_upstreamPort(new QSpinBox),
      m_buttons(new QDialogButtonBox(QDialogButtonBox::Save | QDialogButtonBox::Cancel)),
      m_ai(new QCheckBox(tr("Let AI programs on this computer use SemiProxy"))), m_aiHide(new QCheckBox(tr("Hide critical secrets from them: cookies, tokens, passwords and keys"))),
      m_aiRights(new QComboBox), m_aiPort(new QSpinBox), m_aiToken(settings.ai.token.isEmpty() ? CoreClient::makeAiToken() : settings.ai.token)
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

    section(tr("Servers"), tr("Without HTTP/2 everything goes with HTTP/1.1, which nearly all servers know."));
    m_http2->setChecked(settings.http2);
    all->addWidget(m_http2);

    section(tr("Upstream proxy"), tr("Another proxy that the servers are reached through, by the proxy, Repeater and Intruder. Its password is kept in the "
                                     "settings of this computer, and is not encrypted."));
    m_upstreamKind->setObjectName(u"upstreamKind"_s);
    m_upstreamKind->addItems({tr("None"), tr("HTTP"), tr("SOCKS5")});
    m_upstreamHost->setObjectName(u"upstreamHost"_s);
    m_upstreamHost->setText(settings.upstream.host);
    m_upstreamHost->setPlaceholderText(tr("proxy.example.com"));
    m_upstreamPort->setRange(1, 65535);
    m_upstreamPort->setValue(settings.upstream.port);
    m_upstreamPort->setPrefix(tr("Port "));
    m_upstreamPort->setGroupSeparatorShown(false);
    m_upstreamUser->setText(settings.upstream.user);
    m_upstreamUser->setPlaceholderText(tr("Only if it asks for one"));
    m_upstreamPassword->setText(settings.upstream.password);
    m_upstreamPassword->setEchoMode(QLineEdit::Password);
    m_upstreamExcept->setText(settings.upstream.except.join(u", "_s));
    m_upstreamExcept->setPlaceholderText(tr("localhost, *.internal.example"));
    auto *where = new QHBoxLayout;
    where->addWidget(m_upstreamHost, 1);
    where->addWidget(m_upstreamPort);
    auto *form = new QFormLayout;
    form->setVerticalSpacing(6);
    form->addRow(tr("Kind"), m_upstreamKind);
    form->addRow(tr("Address"), where);
    form->addRow(tr("User name"), m_upstreamUser);
    form->addRow(tr("Password"), m_upstreamPassword);
    form->addRow(tr("Not for"), m_upstreamExcept);
    all->addLayout(form);
    const auto check = [this, form, where] {
        const bool used = m_upstreamKind->currentIndex() > 0;
        form->setRowVisible(where, used);
        for (QLineEdit *edit : {m_upstreamUser, m_upstreamPassword, m_upstreamExcept})
            form->setRowVisible(edit, used);
        m_buttons->button(QDialogButtonBox::Save)->setEnabled(!used || !m_upstreamHost->text().trimmed().isEmpty());
    };
    connect(m_upstreamKind, &QComboBox::currentIndexChanged, this, check);
    connect(m_upstreamHost, &QLineEdit::textChanged, this, check);
    m_upstreamKind->setCurrentIndex(!settings.upstream.on ? 0 : settings.upstream.socks ? 2 : 1);
    check();

    section(tr("AI access"), tr("Claude Code, Cursor, VS Code and others can read your history and work with it, through the Model Context Protocol. "
                                "What they read goes to whoever runs the AI. Requests only go to addresses that a rule of the scope includes."));
    makeAiSection(all);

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
    m_buttons->button(QDialogButtonBox::Save)->setProperty("primary", true);
    m_buttons->setContentsMargins(20, 10, 20, 12);
    connect(m_buttons, &QDialogButtonBox::accepted, this, &SettingsDialog::accept);
    connect(m_buttons, &QDialogButtonBox::rejected, this, &SettingsDialog::reject);
    auto *outside = new QVBoxLayout(this);
    outside->setContentsMargins(0, 0, 0, 0);
    outside->setSpacing(0);
    outside->addWidget(area, 1);
    outside->addWidget(m_buttons);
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

void SettingsDialog::makeAiSection(QVBoxLayout *all)
{
    const AiAccess &ai = m_settings.ai;
    m_ai->setObjectName(u"ai"_s);
    m_ai->setChecked(ai.on);
    m_aiRights->setObjectName(u"aiRights"_s);
    m_aiRights->addItems({tr("Only read"), tr("Read, and send requests into the scope")});
    m_aiRights->setCurrentIndex(ai.send ? 1 : 0);
    m_aiHide->setChecked(ai.hideSecrets);
    m_aiHide->setToolTip(tr("They see a mark in place of each, and can still use it for the same site. What is a secret is guessed from names and shapes, so some "
                            "can get through, and a search can still find out whether a text is there."));
    m_aiPort->setRange(1024, 65535);
    m_aiPort->setValue(ai.port);
    m_aiPort->setPrefix(tr("Port "));
    m_aiPort->setGroupSeparatorShown(false);

    auto *copy = new QPushButton(tr("Copy setup for"));
    copy->setObjectName(u"aiCopy"_s);
    auto *menu = new QMenu(copy);
    // Programs say nothing about a file that they do not look for.
    QLabel *where = plain({});
    where->setObjectName(u"aiWhere"_s);
    const auto offer = [&](const QString &name, const QString &place, auto make) {
        menu->addAction(name, this, [this, make, place, where] {
            AiAccess access;
            access.port = quint16(m_aiPort->value());
            access.token = m_aiToken;
            QGuiApplication::clipboard()->setText(make(access));
            where->setText(place);
        });
    };
    const QString file = tr("Copied. For VS Code save it as .mcp.json in the folder that you open, not in .vscode; for Cursor as .cursor/mcp.json.");
    offer(tr("Claude Code"), tr("Copied. Run it in a terminal."), [](const AiAccess &ai) {
        return u"claude mcp add --transport http semiproxy %1 --header \"Authorization: Bearer %2\""_s.arg(ai.url(), ai.token);
    });
    const auto json = [](const QJsonObject &server) {
        return QString::fromUtf8(QJsonDocument(QJsonObject{{u"mcpServers"_s, QJsonObject{{u"semiproxy"_s, server}}}}).toJson());
    };
    offer(tr("VS Code, Cursor and others that take an address"), file + u' ' + tr("The token is in it, so do not commit or share it."), [json](const AiAccess &ai) {
        return json({{u"type"_s, u"http"_s}, {u"url"_s, ai.url()}, {u"headers"_s, QJsonObject{{u"Authorization"_s, u"Bearer "_s + ai.token}}},
                     {u"tools"_s, QJsonArray{u"*"_s}}});
    });
    offer(tr("Others that start a command"), file, [json](const AiAccess &) {
        QJsonArray arguments{u"--mcp"_s};
        const QStringList own = QCoreApplication::arguments();
        if (const qsizetype data = own.indexOf(u"--data"_s); data > 0 && data + 1 < own.size())
            arguments << u"--data"_s << QDir(own[data + 1]).absolutePath();
        return json({{u"command"_s, QDir::toNativeSeparators(QCoreApplication::applicationFilePath())}, {u"args"_s, arguments}});
    });
    copy->setMenu(menu);
    auto *fresh = new QPushButton(tr("New token"));
    fresh->setObjectName(u"aiToken"_s);
    fresh->setToolTip(tr("Everybody who has the old one is locked out after saving"));
    connect(fresh, &QPushButton::clicked, this, [this, fresh] {
        m_aiToken = CoreClient::makeAiToken();
        fresh->setText(tr("New token made"));
    });

    auto *line = new QHBoxLayout;
    line->addWidget(m_aiRights, 1);
    line->addWidget(m_aiPort);
    auto *buttons = new QHBoxLayout;
    buttons->addWidget(copy);
    buttons->addWidget(fresh);
    buttons->addStretch();
    all->addWidget(m_ai);
    all->addLayout(line);
    all->addWidget(m_aiHide);
    all->addLayout(buttons);
    all->addWidget(where);
    const auto check = [this, copy, fresh] {
        for (QWidget *widget : std::initializer_list<QWidget *>{m_aiRights, m_aiPort, m_aiHide, copy, fresh})
            widget->setEnabled(m_ai->isChecked());
    };
    connect(m_ai, &QCheckBox::toggled, this, check);
    check();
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
    settings.http2 = m_http2->isChecked();
    settings.ai = {m_ai->isChecked(), quint16(m_aiPort->value()), m_ai->isChecked() ? m_aiToken : m_settings.ai.token, m_aiRights->currentIndex() == 1,
                   m_aiHide->isChecked()};
    // What is turned off is still remembered.
    settings.upstream.on = m_upstreamKind->currentIndex() > 0;
    if (settings.upstream.on)
        settings.upstream.socks = m_upstreamKind->currentIndex() == 2;
    settings.upstream.host = m_upstreamHost->text().trimmed();
    settings.upstream.port = quint16(m_upstreamPort->value());
    settings.upstream.user = m_upstreamUser->text();
    settings.upstream.password = m_upstreamPassword->text();
    settings.upstream.except.clear();
    for (const QString &host : m_upstreamExcept->text().split(u',')) {
        if (!host.trimmed().isEmpty())
            settings.upstream.except << host.trimmed();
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

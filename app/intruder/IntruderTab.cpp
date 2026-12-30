#include "IntruderTab.h"

#include "CoreClient.h"
#include "MessageEditor.h"
#include "MessagePane.h"
#include "PayloadPanel.h"
#include "TargetDialog.h"
#include "Tokens.h"

#include <QCheckBox>
#include <QComboBox>
#include <QElapsedTimer>
#include <QFormLayout>
#include <QHBoxLayout>
#include <QLabel>
#include <QLocale>
#include <QMenu>
#include <QPlainTextEdit>
#include <QPointer>
#include <QPushButton>
#include <QShortcut>
#include <QScopedValueRollback>
#include <QScrollArea>
#include <QSpinBox>
#include <QSplitter>
#include <QTimer>
#include <QVBoxLayout>

#include <utility>

using namespace Qt::StringLiterals;

static const QStringList KINDS{u"sniper"_s, u"batteringram"_s, u"pitchfork"_s, u"clusterbomb"_s};
static const QStringList REDIRECTS{u"never"_s, u"samehost"_s, u"inscope"_s, u"always"_s};
static const QByteArray MARK = "§";

static QSpinBox *number(int from, int to, const QString &suffix = {})
{
    auto *box = new QSpinBox;
    box->setRange(from, to);
    box->setSuffix(suffix);
    box->setGroupSeparatorShown(false);
    box->setMaximumWidth(150);
    return box;
}

IntruderTab::IntruderTab(CoreClient *core, const IntruderRequest &request, QWidget *parent)
    : QWidget(parent), m_core(core), m_id(request.id), m_name(request.name), m_request(new MessagePane(tr("Request"), MessagePane::Editor)),
      m_kind(new QComboBox), m_set(new QComboBox), m_redirects(new QComboBox), m_payloads(new PayloadPanel),
      m_start(new QPushButton(tr("Start attack"))), m_targetButton(new QPushButton), m_info(new QLabel), m_later(new QTimer(this))
{
    const Tokens &t = tokens();
    m_kind->addItems({tr("Sniper"), tr("Battering ram"), tr("Pitchfork"), tr("Cluster bomb")});
    m_kind->setItemData(0, tr("One payload set, for one position after the other"), Qt::ToolTipRole);
    m_kind->setItemData(1, tr("One payload set, the same payload in all positions"), Qt::ToolTipRole);
    m_kind->setItemData(2, tr("A payload set for every position, all going on together"), Qt::ToolTipRole);
    m_kind->setItemData(3, tr("A payload set for every position, in every combination"), Qt::ToolTipRole);
    m_start->setObjectName(u"start"_s);
    m_start->setProperty("primary", true);
    m_targetButton->setProperty("flat", true);
    m_info->setTextFormat(Qt::PlainText);

    auto *bar = new QHBoxLayout;
    bar->setContentsMargins(12, 7, 12, 7);
    bar->setSpacing(t.gap);
    bar->addWidget(m_kind);
    bar->addWidget(m_start);
    bar->addWidget(m_info);
    bar->addStretch();
    bar->addWidget(m_targetButton);

    auto *left = new QWidget;
    auto *request_ = new QVBoxLayout(left);
    request_->setContentsMargins(0, 0, 0, 0);
    request_->setSpacing(0);
    auto *marks = new QHBoxLayout;
    marks->setContentsMargins(12, 0, 12, 6);
    marks->setSpacing(t.gap);
    auto *add = new QPushButton(tr("Add §")), *clear = new QPushButton(tr("Clear §")), *automatic = new QPushButton(tr("Auto §"));
    add->setObjectName(u"add"_s);
    clear->setObjectName(u"clear"_s);
    automatic->setObjectName(u"auto"_s);
    add->setToolTip(tr("Put the payload in place of what is chosen"));
    automatic->setToolTip(tr("Mark the values of all parameters and cookies"));
    for (QPushButton *button : {add, clear, automatic})
        marks->addWidget(button);
    marks->addStretch();
    request_->addLayout(marks);
    request_->addWidget(m_request, 1);

    auto *split = new QSplitter;
    split->setChildrenCollapsible(false);
    split->addWidget(left);
    split->addWidget(makeSettings());
    split->setStretchFactor(0, 3);
    split->setStretchFactor(1, 2);

    auto *all = new QVBoxLayout(this);
    all->setContentsMargins(0, 0, 0, 0);
    all->setSpacing(0);
    all->addLayout(bar);
    all->addWidget(split, 1);

    m_request->editor()->setPositionSign(MARK);
    load(request.config);
    m_later->setSingleShot(true);
    m_later->setInterval(400);
    connect(m_later, &QTimer::timeout, this, [this] {
        QElapsedTimer took;
        took.start();
        save();
        check();
        // With very long lists it is noticed, and then it comes less often.
        m_later->setInterval(took.elapsed() > 60 ? 3000 : 400);
    });
    connect(m_start, &QPushButton::clicked, this, &IntruderTab::start);
    connect(m_kind, &QComboBox::currentIndexChanged, this, [this] {
        changed();
        check(); // There may be other payload sets now.
    });
    connect(m_request, &MessagePane::changed, this, &IntruderTab::changed);
    const auto plain = [this] { return CoreClient::clearMarks(m_request->bytes()); };
    const auto toRepeater = [this, plain] { m_core->addRepeaterTab({0, {}, m_target, plain()}); };
    const auto toIntruder = [this, plain] { m_core->addIntruderTab({}, CoreClient::attackConfig(m_target, plain())); };
    connect(new QShortcut(Qt::CTRL | Qt::Key_R, this), &QShortcut::activated, this, toRepeater);
    connect(new QShortcut(Qt::CTRL | Qt::Key_I, this), &QShortcut::activated, this, toIntruder);
    connect(m_request, &MessagePane::menuWanted, this, [this, toRepeater, toIntruder](QMenu *menu) {
        menu->addAction(tr("Send to Intruder") + u'\t' + tr("Ctrl+I"), this, toIntruder);
        menu->addAction(tr("Send to Repeater") + u'\t' + tr("Ctrl+R"), this, toRepeater);
    });
    connect(themeNotifier(), &ThemeNotifier::changed, this, &IntruderTab::check);
    connect(m_payloads, &PayloadPanel::changed, this, &IntruderTab::changed);
    connect(m_set, &QComboBox::activated, this, &IntruderTab::chooseSet);
    connect(add, &QPushButton::clicked, this, &IntruderTab::markSelection);
    connect(clear, &QPushButton::clicked, this, [this] { mark(CoreClient::clearMarks(m_request->bytes())); });
    connect(automatic, &QPushButton::clicked, this, [this] { mark(CoreClient::autoMark(m_request->bytes())); });
    connect(m_targetButton, &QPushButton::clicked, this, [this] {
        const QPointer<IntruderTab> here(this);
        TargetDialog dialog(m_target, window());
        connect(m_core, &CoreClient::projectChanged, &dialog, &QDialog::reject);
        if (dialog.exec() == QDialog::Accepted && here) {
            setTarget(dialog.target());
            changed();
        }
    });
    check();
}

QWidget *IntruderTab::makeSettings()
{
    const Tokens &t = tokens();
    auto *content = new QWidget;
    auto *all = new QVBoxLayout(content);
    all->setContentsMargins(16, 6, 16, 14);
    all->setSpacing(t.gap);
    const auto section = [&](const QString &title) {
        auto *name = new QLabel(title);
        QFont bold = t.ui;
        bold.setWeight(QFont::DemiBold);
        name->setFont(bold);
        if (all->count() > 0)
            all->addSpacing(14);
        all->addWidget(name);
    };
    const auto form = [&] {
        auto *layout = new QFormLayout;
        layout->setVerticalSpacing(6);
        all->addLayout(layout);
        return layout;
    };

    section(tr("Payloads"));
    m_set->setObjectName(u"position"_s);
    m_payloads->addHead(tr("Payload position"), m_set);
    all->addWidget(m_payloads);

    section(tr("Connections"));
    m_connections = number(1, 10'000);
    m_connections->setObjectName(u"connections"_s);
    m_delay = number(0, 3'600'000, tr(" ms"));
    m_jitter = number(0, 3'600'000, tr(" ms"));
    m_retries = number(0, 100);
    m_timeout = number(1, 3600, tr(" s"));
    auto *connections = form();
    connections->addRow(tr("At the same time"), m_connections);
    connections->addRow(tr("Delay between requests"), m_delay);
    connections->addRow(tr("Random extra delay, up to"), m_jitter);
    connections->addRow(tr("Retries after a failure"), m_retries);
    connections->addRow(tr("Give up after"), m_timeout);

    section(tr("Requests"));
    m_updateLength = new QCheckBox(tr("Update Content-Length"));
    m_closeConnection = new QCheckBox(tr("Close the connection after each request"));
    m_redirects->addItems({tr("Never"), tr("On-site only"), tr("In-scope only"), tr("Always")});
    all->addWidget(m_updateLength);
    all->addWidget(m_closeConnection);
    form()->addRow(tr("Follow redirections"), m_redirects);

    section(tr("Grep – match"));
    m_matches = new QPlainTextEdit;
    m_matches->setPlaceholderText(tr("Mark answers that have these texts, one in every line"));
    m_matchRegex = new QCheckBox(tr("They are regular expressions"));
    all->addWidget(m_matches);
    all->addWidget(m_matchRegex);

    section(tr("Grep – extract"));
    m_extracts = new QPlainTextEdit;
    m_extracts->setPlaceholderText(tr("Show what these regular expressions find, one in every line.\nWith a group, only the group: token=(\\w+)"));
    all->addWidget(m_extracts);
    for (QPlainTextEdit *edit : {m_matches, m_extracts}) {
        edit->setFont(t.mono);
        edit->setFixedHeight(76);
        connect(edit, &QPlainTextEdit::textChanged, this, &IntruderTab::changed);
    }
    all->addStretch();
    for (QSpinBox *box : {m_connections, m_delay, m_jitter, m_retries, m_timeout})
        connect(box, &QSpinBox::valueChanged, this, &IntruderTab::changed);
    for (QCheckBox *box : {m_updateLength, m_closeConnection, m_matchRegex})
        connect(box, &QCheckBox::toggled, this, &IntruderTab::changed);
    connect(m_redirects, &QComboBox::currentIndexChanged, this, &IntruderTab::changed);

    auto *area = new QScrollArea;
    area->setWidget(content);
    area->setWidgetResizable(true);
    area->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    area->setMinimumWidth(380);
    return area;
}

static QStringList lines(const QPlainTextEdit *edit)
{
    return edit->toPlainText().split(u'\n', Qt::SkipEmptyParts);
}

QJsonObject IntruderTab::config() const
{
    QList<QJsonObject> sets = m_sets;
    if (m_shownSet < sets.size())
        sets[m_shownSet] = m_payloads->set();
    QJsonArray setArray, matches;
    for (const QJsonObject &set : sets)
        setArray << set;
    for (const QString &line : lines(m_matches))
        matches << QJsonObject{{u"text"_s, line}, {u"regex"_s, m_matchRegex->isChecked()}};
    const QJsonObject target{{u"host"_s, m_target.host}, {u"port"_s, m_target.port}, {u"tls"_s, m_target.tls},
                             {u"sni"_s, m_target.otherSni ? QJsonValue(m_target.sni) : QJsonValue()}};
    return {{u"target"_s, target},
            {u"request"_s, QString::fromLatin1(m_request->bytes().toBase64())},
            {u"kind"_s, KINDS[m_kind->currentIndex()]},
            {u"sets"_s, setArray},
            {u"connections"_s, m_connections->value()},
            {u"delay_ms"_s, m_delay->value()},
            {u"jitter_ms"_s, m_jitter->value()},
            {u"retries"_s, m_retries->value()},
            {u"retry_wait_ms"_s, 2000},
            {u"timeout_s"_s, m_timeout->value()},
            {u"update_length"_s, m_updateLength->isChecked()},
            {u"close_connection"_s, m_closeConnection->isChecked()},
            {u"redirects"_s, REDIRECTS[m_redirects->currentIndex()]},
            {u"matches"_s, matches},
            {u"extracts"_s, QJsonArray::fromStringList(lines(m_extracts))}};
}

void IntruderTab::load(const QJsonObject &config)
{
    const QScopedValueRollback loading(m_loading, true);
    const QJsonObject target = config[u"target"_s].toObject();
    setTarget({target[u"host"_s].toString(), quint16(target[u"port"_s].toInt()), target[u"tls"_s].toBool(), target[u"sni"_s].isString(),
               target[u"sni"_s].toString()});
    m_request->setMessage({QByteArray::fromBase64(config[u"request"_s].toString().toLatin1()), {}, {}, {}});
    m_kind->setCurrentIndex(int(std::max<qsizetype>(0, KINDS.indexOf(config[u"kind"_s].toString()))));
    m_sets.clear();
    for (const QJsonValue &set : config[u"sets"_s].toArray())
        m_sets << set.toObject();
    if (m_sets.isEmpty())
        m_sets << PayloadPanel::emptySet();
    m_shownSet = 0;
    m_payloads->show(m_sets.first());
    m_connections->setValue(config[u"connections"_s].toInt(10));
    m_delay->setValue(config[u"delay_ms"_s].toInt());
    m_jitter->setValue(config[u"jitter_ms"_s].toInt());
    m_retries->setValue(config[u"retries"_s].toInt(3));
    m_timeout->setValue(config[u"timeout_s"_s].toInt(60));
    m_updateLength->setChecked(config[u"update_length"_s].toBool(true));
    m_closeConnection->setChecked(config[u"close_connection"_s].toBool());
    m_redirects->setCurrentIndex(int(std::max<qsizetype>(0, REDIRECTS.indexOf(config[u"redirects"_s].toString()))));
    QStringList matches, extracts;
    for (const QJsonValue &match : config[u"matches"_s].toArray()) {
        matches << match[u"text"_s].toString();
        m_matchRegex->setChecked(match[u"regex"_s].toBool());
    }
    for (const QJsonValue &extract : config[u"extracts"_s].toArray())
        extracts << extract.toString();
    m_matches->setPlainText(matches.join(u'\n'));
    m_extracts->setPlainText(extracts.join(u'\n'));
}

void IntruderTab::setTarget(const Target &target)
{
    m_target = target;
    m_targetButton->setText(tr("Target: %1").arg(target.host.isEmpty() ? tr("not set") : target.url()));
}

void IntruderTab::setName(const QString &name)
{
    m_name = name;
    m_unsaved = true;
    save();
}

void IntruderTab::save()
{
    if (std::exchange(m_unsaved, false))
        m_core->saveIntruderTab({m_id, m_name, config()});
}

void IntruderTab::changed()
{
    if (m_loading)
        return;
    m_unsaved = true;
    m_later->start();
}

int IntruderTab::positions() const
{
    return int(m_request->bytes().count(MARK) / 2);
}

void IntruderTab::chooseSet(int set)
{
    if (set < 0 || set >= m_sets.size())
        return;
    m_sets[m_shownSet] = m_payloads->set();
    m_shownSet = set;
    m_payloads->show(m_sets[set]);
    m_set->setCurrentIndex(set);
}

// Brings the number of payload sets in line with the positions, and tells what will happen.
void IntruderTab::check()
{
    const bool several = m_kind->currentIndex() >= 2;
    const int needed = several ? std::max(1, positions()) : 1;
    m_sets[m_shownSet] = m_payloads->set();
    // More than are needed are kept: somebody may only have taken away a mark for a moment.
    while (m_sets.size() < needed)
        m_sets << PayloadPanel::emptySet();
    QStringList names{tr("All payload positions")};
    if (several) {
        const QByteArray text = m_request->bytes();
        names.clear();
        qsizetype from = 0;
        for (int i = 0; i < needed; ++i) {
            const qsizetype start = text.indexOf(MARK, from), end = start < 0 ? -1 : text.indexOf(MARK, start + MARK.size());
            const QByteArray value = end < 0 ? QByteArray() : text.mid(start + MARK.size(), end - start - MARK.size());
            from = end < 0 ? text.size() : end + MARK.size();
            names << tr("%1 – %2").arg(i + 1).arg(QString::fromUtf8(value.left(40)).simplified());
        }
    }
    QStringList shown;
    for (int i = 0; i < m_set->count(); ++i)
        shown << m_set->itemText(i);
    if (shown != names) {
        const QSignalBlocker quiet(m_set);
        m_set->clear();
        m_set->addItems(names);
    }
    m_set->setEnabled(several);
    if (m_shownSet >= needed)
        chooseSet(0);
    m_set->setCurrentIndex(m_shownSet);

    QString error;
    const qint64 total = CoreClient::checkAttack(config(), &error);
    if (error.isEmpty() && total == 1)
        error = tr("There are no payloads yet");
    m_payloads->setRequestCount(total < 0 ? tr("Endless") : QLocale::c().toString(error.isEmpty() ? total : 0));
    m_start->setEnabled(error.isEmpty());
    m_info->setText(!error.isEmpty() ? error : total < 0 ? tr("As many requests as you like") : tr("%1 requests").arg(QLocale::c().toString(total)));
    QPalette palette;
    palette.setColor(QPalette::WindowText, error.isEmpty() ? tokens().dim : tokens().s4);
    m_info->setPalette(palette);
}

QString IntruderTab::infoText() const
{
    return m_info->text();
}

void IntruderTab::mark(const QByteArray &request)
{
    MessageEditor *editor = m_request->editor();
    if (request == editor->bytes())
        return;
    const sptr_t line = editor->send(SCI_GETFIRSTVISIBLELINE);
    editor->send(SCI_SELECTALL);
    editor->replaceSelection(request); // So that it can be undone.
    editor->send(SCI_SETEMPTYSELECTION);
    editor->send(SCI_SETFIRSTVISIBLELINE, uptr_t(line));
    save();
    check();
}

void IntruderTab::markSelection()
{
    MessageEditor *editor = m_request->editor();
    editor->replaceSelection(MARK + editor->selection() + MARK);
    editor->send(SCI_SETEMPTYSELECTION, uptr_t(editor->send(SCI_GETSELECTIONEND)));
    save();
    check();
}

void IntruderTab::start()
{
    if (m_target.host.isEmpty()) {
        const QPointer<IntruderTab> here(this);
        m_targetButton->click();
        if (!here || m_target.host.isEmpty())
            return;
    }
    save();
    QString error;
    const quint64 attack = m_core->startAttack(m_name, config(), &error);
    if (error.isEmpty())
        emit started(attack);
    else
        m_info->setText(error);
}

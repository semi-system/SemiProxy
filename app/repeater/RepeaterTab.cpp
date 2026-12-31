#include "RepeaterTab.h"

#include "CoreClient.h"
#include "MessageEditor.h"
#include "MessagePane.h"
#include "TargetDialog.h"
#include "Tokens.h"

#include <QHBoxLayout>
#include <QLabel>
#include <QLocale>
#include <QMenu>
#include <QPointer>
#include <QPushButton>
#include <QShortcut>
#include <QSplitter>
#include <QTimer>
#include <QVBoxLayout>

#include <utility>

using namespace Qt::StringLiterals;

RepeaterTab::RepeaterTab(CoreClient *core, const RepeaterRequest &request, QWidget *parent)
    : QWidget(parent), m_core(core), m_id(request.id), m_name(request.name), m_target(request.target),
      m_request(new MessagePane(tr("Request"), MessagePane::Editor)), m_response(new MessagePane(tr("Response"))),
      m_send(new QPushButton(tr("Send"))), m_cancel(new QPushButton(tr("Cancel"))), m_back(new QPushButton(u"<"_s)),
      m_forth(new QPushButton(u">"_s)), m_targetButton(new QPushButton), m_status(new QLabel), m_saving(new QTimer(this)), m_shown(request.request)
{
    auto *bar = new QHBoxLayout;
    bar->setContentsMargins(12, 7, 12, 7);
    bar->setSpacing(tokens().gap);
    m_send->setObjectName(u"send"_s);
    m_send->setProperty("primary", true);
    m_send->setToolTip(tr("Ctrl+Space"));
    m_cancel->setObjectName(u"cancel"_s);
    m_back->setObjectName(u"back"_s);
    m_back->setToolTip(tr("What was sent before"));
    m_forth->setObjectName(u"forth"_s);
    m_forth->setToolTip(tr("What was sent after this"));
    m_targetButton->setProperty("flat", true);
    m_targetButton->setToolTip(tr("Change where it is sent"));
    for (QPushButton *button : {m_send, m_cancel, m_back, m_forth})
        bar->addWidget(button);
    bar->addStretch();
    bar->addWidget(m_targetButton);

    auto *split = new QSplitter;
    split->setChildrenCollapsible(false);
    split->addWidget(m_request);
    split->addWidget(m_response);
    m_status->setContentsMargins(12, 4, 12, 4);
    m_status->setAlignment(Qt::AlignRight);
    m_status->setTextFormat(Qt::PlainText);
    m_status->setForegroundRole(QPalette::PlaceholderText);

    auto *all = new QVBoxLayout(this);
    all->setContentsMargins(0, 0, 0, 0);
    all->setSpacing(0);
    all->addLayout(bar);
    all->addWidget(split, 1);
    all->addWidget(m_status);

    m_request->setMessage({request.request, {}, {}, {}});
    setTarget(request.target);
    m_unsaved = false;
    m_entries = core->repeaterEntries(m_id);
    if (!m_entries.isEmpty()) {
        m_at = int(m_entries.size()) - 1;
        m_responseLoad = core->loadRepeaterEntry(m_entries.last(), true);
    }

    m_saving->setSingleShot(true);
    m_saving->setInterval(500);
    connect(m_saving, &QTimer::timeout, this, &RepeaterTab::save);
    connect(m_request, &MessagePane::changed, this, [this] {
        m_unsaved = true;
        m_saving->start();
    });
    connect(m_send, &QPushButton::clicked, this, &RepeaterTab::send);
    connect(m_cancel, &QPushButton::clicked, this, &RepeaterTab::cancel);
    connect(m_back, &QPushButton::clicked, this, [this] { go(m_at - 1); });
    connect(m_forth, &QPushButton::clicked, this, [this] { go(m_at + 1); });
    connect(m_targetButton, &QPushButton::clicked, this, &RepeaterTab::editTarget);
    connect(new QShortcut(Qt::CTRL | Qt::Key_Space, this), &QShortcut::activated, this, &RepeaterTab::send);
    const auto toIntruder = [this] { m_core->addIntruderTab({}, CoreClient::attackConfig(m_target, m_request->bytes())); };
    const auto toRepeater = [this] { m_core->addRepeaterTab({0, {}, m_target, m_request->bytes()}); };
    connect(new QShortcut(Qt::CTRL | Qt::Key_I, this), &QShortcut::activated, this, toIntruder);
    connect(new QShortcut(Qt::CTRL | Qt::Key_R, this), &QShortcut::activated, this, toRepeater);
    connect(m_request, &MessagePane::menuWanted, this, [this, toIntruder, toRepeater](QMenu *menu) {
        menu->addAction(tr("Send to Intruder") + u'\t' + tr("Ctrl+I"), this, toIntruder);
        menu->addAction(tr("Send to Repeater") + u'\t' + tr("Ctrl+R"), this, toRepeater);
    });
    connect(core, &CoreClient::messageReady, this, [this](quint64 load, bool, const MessageView &message) {
        if (load == m_requestLoad) {
            m_shown = message.head + message.body;
            m_request->setMessage({m_shown, {}, {}, {}});
        } else if (load == m_responseLoad) {
            m_response->setMessage(message);
        }
    });
    showButtons();
}

void RepeaterTab::setName(const QString &name)
{
    m_name = name;
    m_unsaved = true;
    save();
}

void RepeaterTab::setTarget(const Target &target)
{
    m_target = target;
    m_targetButton->setText(tr("Target: %1").arg(target.host.isEmpty() ? tr("not set") : target.url()));
    m_unsaved = true;
    m_saving->start();
    showButtons();
}

// Tells whether this tab is still there: another project may have come while it was asked.
bool RepeaterTab::editTarget()
{
    const QPointer<RepeaterTab> here(this);
    TargetDialog dialog(m_target, window());
    connect(m_core, &CoreClient::projectChanged, &dialog, &QDialog::reject);
    const bool accepted = dialog.exec() == QDialog::Accepted;
    if (here && accepted)
        setTarget(dialog.target());
    return here;
}

QString RepeaterTab::statusText() const
{
    return m_status->text();
}

void RepeaterTab::save()
{
    m_saving->stop();
    if (std::exchange(m_unsaved, false))
        m_core->saveRepeaterTab({m_id, m_name, m_target, m_request->bytes()});
}

void RepeaterTab::send()
{
    if (m_sending)
        return;
    if (m_target.host.isEmpty()) {
        if (!editTarget() || m_target.host.isEmpty())
            return;
    }
    save();
    m_sending = true;
    m_draft.reset();
    m_sent = m_request->bytes();
    m_status->setText(tr("Waiting for %1…").arg(m_target.url()));
    m_core->repeat({m_id, m_name, m_target, m_request->bytes()}, m_options);
    showButtons();
}

void RepeaterTab::cancel()
{
    m_core->cancelRepeat(m_id);
    m_sending = false;
    showButtons();
    m_status->setText(tr("Cancelled"));
}

void RepeaterTab::done(quint64 entry)
{
    // Without it an AI has sent something from here, and not the user.
    const bool mine = std::exchange(m_sending, false);
    if (!entry) {
        showButtons();
        if (mine)
            m_status->setText(tr("It was sent, but the answer could not be kept"));
        return;
    }
    const bool typed = m_request->bytes() != (mine ? m_sent : m_shown);
    const bool browsed = mine && m_request->bytes() == m_shown;
    const bool atEnd = m_at == m_entries.size() - 1;
    m_entries << entry;
    if (!mine && (typed || !atEnd))
        return showButtons();
    m_at = int(m_entries.size()) - 1;
    if (mine)
        m_shown = m_sent;
    if (!mine || (typed && browsed)) {
        // What stands there belongs to another answer.
        m_requestLoad = m_core->loadRepeaterEntry(entry, false);
        setTarget(m_core->repeaterEntry(entry).target);
    }
    m_responseLoad = m_core->loadRepeaterEntry(entry, true);
    showButtons();
}

void RepeaterTab::go(int place)
{
    if (place < 0 || place > m_entries.size() - (m_draft ? 0 : 1))
        return;
    // Nothing that was typed is ever lost by looking at something else.
    if (m_request->bytes() != m_shown)
        m_draft = m_request->bytes();
    if (place == m_entries.size()) {
        // Back to what was not sent yet.
        m_shown = *m_draft;
        m_requestLoad = m_responseLoad = 0; // Whatever is on its way comes too late.
        m_request->setMessage({m_shown, {}, {}, {}});
        m_response->clear();
    } else {
        m_requestLoad = m_core->loadRepeaterEntry(m_entries[place], false);
        m_responseLoad = m_core->loadRepeaterEntry(m_entries[place], true);
        setTarget(m_core->repeaterEntry(m_entries[place]).target);
    }
    m_at = place;
    showButtons();
}

void RepeaterTab::showButtons()
{
    m_send->setEnabled(!m_sending);
    m_cancel->setEnabled(m_sending);
    m_back->setEnabled(m_at > 0);
    m_forth->setEnabled(m_at >= 0 && m_at < m_entries.size() - (m_draft ? 0 : 1));
    if (m_sending || m_at < 0 || m_at >= m_entries.size())
        return;
    const RepeaterEntry entry = m_core->repeaterEntry(m_entries[m_at]);
    QStringList parts;
    if (m_entries.size() > 1)
        parts << tr("%1 of %2").arg(m_at + 1).arg(m_entries.size());
    if (entry.redirects > 0)
        parts << tr("%n redirect(s)", nullptr, entry.redirects);
    if (entry.status)
        parts << tr("%1 bytes").arg(QLocale::c().toString(entry.length));
    parts << tr("%1 ms").arg(QLocale::c().toString(entry.totalMs));
    m_status->setText(parts.join(u"  |  "_s));
}

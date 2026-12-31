#include "AttackWindow.h"

#include "CoreClient.h"
#include "DataTable.h"
#include "MessagePane.h"
#include "ResultModel.h"
#include "Tokens.h"

#include <QClipboard>
#include <QCloseEvent>
#include <QGuiApplication>
#include <QHBoxLayout>
#include <QHeaderView>
#include <QLabel>
#include <QLineEdit>
#include <QLocale>
#include <QMenu>
#include <QMessageBox>
#include <QPointer>
#include <QProgressBar>
#include <QPushButton>
#include <QScopedValueRollback>
#include <QShortcut>
#include <QSplitter>
#include <QTimer>
#include <QVBoxLayout>

using namespace Qt::StringLiterals;

AttackWindow::AttackWindow(CoreClient *core, quint64 id, QWidget *parent)
    : QWidget(parent, Qt::Window), m_core(core), m_id(id), m_table(new DataTable), m_request(new MessagePane(tr("Request"))),
      m_response(new MessagePane(tr("Response"))), m_status(new QLabel), m_progress(new QProgressBar), m_pause(new QPushButton),
      m_stop(new QPushButton(tr("Stop"))), m_text(new QLineEdit)
{
    setAttribute(Qt::WA_DeleteOnClose);
    core->openAttack(id);
    const AttackInfo info = core->attack(id);
    m_model = new ResultModel(core, info, this);
    setWindowTitle(tr("Attack %1 on %2").arg(info.name, info.config[u"target"_s][u"host"_s].toString()));
    resize(1100, 760);

    auto *bar = new QHBoxLayout;
    bar->setContentsMargins(12, 8, 12, 8);
    bar->setSpacing(tokens().gap);
    m_pause->setObjectName(u"pause"_s);
    m_stop->setObjectName(u"stop"_s);
    m_text->setObjectName(u"filter"_s);
    m_text->setPlaceholderText(tr("Filter by words, such as a payload or 200"));
    m_text->setClearButtonEnabled(true);
    m_progress->setTextVisible(false);
    m_progress->setFixedSize(160, 6);
    m_status->setTextFormat(Qt::PlainText);
    for (QPushButton *button : {m_pause, m_stop})
        bar->addWidget(button);
    bar->addWidget(m_progress);
    bar->addWidget(m_status);
    bar->addStretch();
    bar->addWidget(m_text);
    m_text->setMinimumWidth(280);

    m_table->setModel(m_model);
    m_table->horizontalHeader()->setSortIndicator(0, Qt::AscendingOrder);
    m_table->setSortingEnabled(true);
    for (int i = 0; i < m_model->columnCount(); ++i) {
        const QString name = m_model->headerData(i, Qt::Horizontal).toString();
        const bool payload = name.startsWith(tr("Payload")), last = i == m_model->columnCount() - 1;
        m_table->setColumnWidth(i, i == 0 ? 74 : payload ? 230 : last ? 200 : std::clamp(m_table->horizontalHeader()->fontMetrics().horizontalAdvance(name) + 40, 84, 220));
    }

    m_request->setObjectName(u"requestPane"_s);
    m_response->setObjectName(u"responsePane"_s);
    auto *messages = new QSplitter;
    messages->setChildrenCollapsible(false);
    messages->addWidget(m_request);
    messages->addWidget(m_response);
    auto *split = new QSplitter(Qt::Vertical);
    split->setChildrenCollapsible(false);
    split->addWidget(m_table);
    split->addWidget(messages);
    split->setStretchFactor(0, 1);
    split->setStretchFactor(1, 1);

    auto *all = new QVBoxLayout(this);
    all->setContentsMargins(0, 0, 0, 0);
    all->setSpacing(0);
    all->addLayout(bar);
    all->addWidget(split, 1);

    connect(core, &CoreClient::attackChanged, this, [this](quint64 changed) {
        if (changed == m_id)
            refresh();
    });
    connect(m_pause, &QPushButton::clicked, this, [this] {
        const bool paused = m_core->attack(m_id).phase == AttackInfo::Paused;
        m_core->setAttackPhase(m_id, paused ? AttackInfo::Running : AttackInfo::Paused);
        showState();
    });
    connect(m_stop, &QPushButton::clicked, this, [this] {
        m_core->setAttackPhase(m_id, AttackInfo::Stopped);
        showState();
    });
    auto *typing = new QTimer(this);
    typing->setSingleShot(true);
    typing->setInterval(200);
    connect(m_text, &QLineEdit::textChanged, typing, qOverload<>(&QTimer::start));
    connect(typing, &QTimer::timeout, this, [this] { m_model->setText(m_text->text()); });
    connect(m_table->selectionModel(), &QItemSelectionModel::currentRowChanged, this, &AttackWindow::choose);
    connect(m_table, &QTableView::customContextMenuRequested, this, &AttackWindow::openMenu);
    connect(core, &CoreClient::messageReady, this, [this](quint64 load, bool, const MessageView &message) {
        if (load == m_requestLoad)
            m_request->setMessage(message);
        else if (load == m_responseLoad)
            m_response->setMessage(message);
    });
    for (MessagePane *pane : {m_request, m_response}) {
        connect(pane, &MessagePane::menuWanted, this, [this](QMenu *menu) {
            menu->addAction(tr("Send to Intruder") + u'\t' + tr("Ctrl+I"), this, &AttackWindow::sendToIntruder)->setEnabled(m_number >= 0);
            menu->addAction(tr("Send to Repeater") + u'\t' + tr("Ctrl+R"), this, &AttackWindow::sendToRepeater)->setEnabled(m_number >= 0);
        });
    }
    connect(new QShortcut(Qt::CTRL | Qt::Key_R, this), &QShortcut::activated, this, &AttackWindow::sendToRepeater);
    connect(new QShortcut(Qt::CTRL | Qt::Key_I, this), &QShortcut::activated, this, &AttackWindow::sendToIntruder);
    m_table->setFocus();
    showState();
}

QString AttackWindow::statusText() const
{
    return m_status->text();
}

void AttackWindow::showState()
{
    const AttackInfo info = m_core->attack(m_id);
    const bool running = info.phase == AttackInfo::Running || info.phase == AttackInfo::Paused;
    m_pause->setText(info.phase == AttackInfo::Paused ? tr("Resume") : tr("Pause"));
    m_pause->setVisible(running);
    m_stop->setVisible(running);
    m_progress->setVisible(running);
    m_progress->setRange(0, info.total < 0 ? 0 : 1000);
    if (info.total > 0)
        m_progress->setValue(int(info.sent * 1000 / quint64(info.total)));
    static const QStringList names{tr("Running"), tr("Paused"), tr("Finished"), tr("Stopped")};
    const QLocale c = QLocale::c();
    QString text = info.total < 0 ? tr("%1: %2 requests").arg(names[info.phase], c.toString(info.sent))
                                  : tr("%1: %2 of %3 requests").arg(names[info.phase], c.toString(info.sent), c.toString(info.total));
    if (info.failed > 0)
        text += tr(", %1 failed").arg(c.toString(info.failed));
    if (!info.problem.isEmpty())
        text += u". "_s + info.problem;
    m_status->setText(text);
}

void AttackWindow::refresh()
{
    showState();
    const bool atEnd = m_table->isAtEnd();
    const int top = m_table->topRow(), chosen = m_table->currentIndex().row();
    {
        // The row that is shown stays, although the table is made anew.
        const QScopedValueRollback refreshing(m_refreshing, true);
        m_model->refresh();
        if (chosen >= 0) {
            const int row = m_model->row(chosen).number == quint64(m_number) ? chosen : m_model->rowOf(quint64(m_number));
            if (row >= 0)
                m_table->setCurrentIndex(m_model->index(row, 0));
        }
    }
    m_table->scrollToTopRow(atEnd ? m_model->rowCount() : std::max(0, top));
}

void AttackWindow::choose(const QModelIndex &index)
{
    if (!index.isValid() || m_refreshing)
        return;
    m_number = qint64(m_model->row(index.row()).number);
    m_requestLoad = m_core->loadResult(m_id, quint64(m_number), false);
    m_responseLoad = m_core->loadResult(m_id, quint64(m_number), true);
}

Target AttackWindow::target() const
{
    const QJsonObject target = m_core->attack(m_id).config[u"target"_s].toObject();
    return {target[u"host"_s].toString(), quint16(target[u"port"_s].toInt()), target[u"tls"_s].toBool(), target[u"sni"_s].isString(),
            target[u"sni"_s].toString()};
}

void AttackWindow::sendToRepeater()
{
    if (m_number >= 0)
        m_core->addRepeaterTab({0, {}, target(), m_request->bytes()});
}

void AttackWindow::sendToIntruder()
{
    if (m_number >= 0)
        m_core->addIntruderTab({}, CoreClient::attackConfig(target(), m_request->bytes()));
}

void AttackWindow::openMenu(const QPoint &place)
{
    const QModelIndex index = m_table->indexAt(place);
    if (!index.isValid())
        return;
    const AttackResult row = m_model->row(index.row());
    QMenu menu;
    menu.addAction(tr("Send to Intruder") + u'\t' + tr("Ctrl+I"), this, &AttackWindow::sendToIntruder);
    menu.addAction(tr("Send to Repeater") + u'\t' + tr("Ctrl+R"), this, &AttackWindow::sendToRepeater);
    menu.addSeparator();
    menu.addAction(tr("Copy payload"), this, [row] { QGuiApplication::clipboard()->setText(row.payloads.join(u'\n')); })->setEnabled(!row.payloads.isEmpty());
    menu.exec(m_table->viewport()->mapToGlobal(place));
}

void AttackWindow::closeEvent(QCloseEvent *event)
{
    const AttackInfo::Phase phase = m_core->attack(m_id).phase;
    if (phase == AttackInfo::Running || phase == AttackInfo::Paused) {
        const QPointer<AttackWindow> here(this);
        QMessageBox box(QMessageBox::Question, windowTitle(), tr("Stop the attack?"), QMessageBox::Cancel);
        connect(m_core, &CoreClient::projectChanged, &box, &QDialog::reject);
        box.setInformativeText(tr("It ends when its window is closed. The results stay in the project, see Intruder in the menu."));
        QPushButton *stop = box.addButton(tr("Stop"), QMessageBox::AcceptRole);
        box.exec();
        if (!here)
            return; // Another project has come, and has taken it away.
        if (box.clickedButton() != stop)
            return event->ignore();
    }
    m_core->closeAttack(m_id);
    event->accept();
}

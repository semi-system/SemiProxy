#include "PayloadPanel.h"

#include "CoreClient.h"
#include "RuleDialog.h"
#include "Tokens.h"

#include <QCheckBox>
#include <QClipboard>
#include <QComboBox>
#include <QFile>
#include <QFileDialog>
#include <QFormLayout>
#include <QGridLayout>
#include <QGuiApplication>
#include <QHBoxLayout>
#include <QJsonArray>
#include <QLabel>
#include <QLineEdit>
#include <QListWidget>
#include <QLocale>
#include <QMenu>
#include <QMessageBox>
#include <QPlainTextEdit>
#include <QPushButton>
#include <QRegularExpressionValidator>
#include <QScopedValueRollback>
#include <QSpinBox>
#include <QStackedWidget>
#include <QTextCursor>
#include <QTimer>
#include <QVBoxLayout>

using namespace Qt::StringLiterals;

// Those of Burp, and the space, which would end the target of a request.
static const QString SIGNS = u" ./\\=<>?+&*;:\"{}|^`#"_s;
static const int BUTTONS = 98; // The same width in both columns.
// Everything in the list is text in a window, and saved with the tab.
static const qint64 LARGEST_LIST = 8 << 20;
static const QStringList KINDS{u"list"_s, u"file"_s, u"numbers"_s, u"brute"_s, u"null"_s};
static QSpinBox *number(int from, int to, int value)
{
    auto *box = new QSpinBox;
    box->setRange(from, to);
    box->setValue(value);
    box->setGroupSeparatorShown(false);
    box->setMaximumWidth(150);
    return box;
}

PayloadPanel::PayloadPanel(QWidget *parent)
    : QWidget(parent), m_kind(new QComboBox), m_sources(new QStackedWidget), m_head(new QFormLayout), m_payloadCount(new QLabel), m_requestCount(new QLabel),
      m_encode(new QCheckBox(tr("URL-encode these characters"))),
      m_signs(new QLineEdit)
{
    m_kind->addItems({tr("Simple list"), tr("File, line by line"), tr("Numbers"), tr("Brute force"), tr("Null payloads")});
    makeSources();
    m_signs->setFont(tokens().mono);

    auto *all = new QVBoxLayout(this);
    all->setContentsMargins(0, 0, 0, 0);
    all->setSpacing(tokens().gap);
    m_head->setVerticalSpacing(6);
    m_head->addRow(tr("Payload type"), m_kind);
    m_head->addRow(tr("Payload count"), m_payloadCount);
    m_head->addRow(tr("Request count"), m_requestCount);
    all->addLayout(m_head);
    const auto section = [all](const QString &title, const QString &about) {
        auto *name = new QLabel(title), *text = new QLabel(about);
        QFont bold = tokens().ui;
        bold.setWeight(QFont::DemiBold);
        name->setFont(bold);
        text->setForegroundRole(QPalette::PlaceholderText);
        text->setWordWrap(true);
        all->addSpacing(10);
        all->addWidget(name);
        all->addWidget(text);
    };
    section(tr("Payload configuration"), tr("What is put in place of what is marked in the request."));
    all->addWidget(m_sources);
    section(tr("Payload processing"), tr("Every payload goes through these rules, one after the other, before it is used."));
    makeSteps();
    section(tr("Payload encoding"), tr("These characters would mean something else in most parts of a request."));
    all->addWidget(m_encode);
    all->addWidget(m_signs);

    connect(m_kind, &QComboBox::currentIndexChanged, this, [this](int kind) {
        m_sources->setCurrentIndex(kind);
        emit changed();
    });
    // Not for every key: a file or a list can be very long.
    auto *later = new QTimer(this);
    later->setSingleShot(true);
    later->setInterval(300);
    connect(this, &PayloadPanel::changed, later, qOverload<>(&QTimer::start));
    connect(later, &QTimer::timeout, this, &PayloadPanel::showCount);
    connect(m_encode, &QCheckBox::toggled, m_signs, &QLineEdit::setEnabled);
    connect(m_encode, &QCheckBox::toggled, this, &PayloadPanel::changed);
    connect(m_signs, &QLineEdit::textEdited, this, &PayloadPanel::changed);
    show(emptySet());
}

void PayloadPanel::makeSources()
{
    const auto page = [this] {
        auto *widget = new QWidget;
        m_sources->addWidget(widget);
        return widget;
    };
    const auto form = [](QWidget *widget) {
        auto *layout = new QFormLayout(widget);
        layout->setContentsMargins(0, 0, 0, 0);
        layout->setVerticalSpacing(6);
        return layout;
    };

    auto *list = new QGridLayout(page());
    list->setContentsMargins(0, 0, 0, 0);
    list->setSpacing(6);
    m_items = new QPlainTextEdit;
    m_items->setPlaceholderText(tr("One payload in every line"));
    m_items->setFont(tokens().mono);
    m_items->setLineWrapMode(QPlainTextEdit::NoWrap);
    int row = 0;
    const auto button = [&](const QString &name, const QString &id, auto run) {
        auto *button = new QPushButton(name);
        button->setObjectName(id);
        list->addWidget(button, row++, 0);
        connect(button, &QPushButton::clicked, this, run);
    };
    button(tr("Paste"), u"paste"_s, [this] { addItems(QGuiApplication::clipboard()->text()); });
    button(tr("Load…"), u"load"_s, [this] {
        const QString path = QFileDialog::getOpenFileName(this, tr("Add payloads"));
        if (path.isEmpty())
            return;
        if (const QString problem = loadItems(path); !problem.isEmpty())
            QMessageBox::warning(this, tr("Add payloads"), problem);
    });
    button(tr("Remove"), u"remove"_s, [this] { removeItems(); });
    button(tr("Clear"), u"clearItems"_s, [this] { replaceItems({}); });
    button(tr("Deduplicate"), u"deduplicate"_s, [this] {
        QStringList items = m_items->toPlainText().split(u'\n');
        if (items.removeDuplicates() > 0)
            replaceItems(items.join(u'\n'));
    });
    list->addWidget(m_items, 0, 1, row, 1);
    m_items->setMinimumHeight(170);
    auto *item = new QLineEdit;
    item->setObjectName(u"item"_s);
    item->setFont(tokens().mono);
    item->setPlaceholderText(tr("Enter a new item"));
    list->addWidget(item, row, 1);
    const auto add = [this, item] {
        if (item->text().isEmpty())
            return;
        addItems(item->text());
        item->clear();
    };
    button(tr("Add"), u"addItem"_s, add);
    connect(item, &QLineEdit::returnPressed, this, add);
    auto *ready = new QPushButton(tr("Add from list"));
    ready->setObjectName(u"lists"_s);
    auto *lists = new QMenu(ready);
    for (const QString &name : CoreClient::listNames())
        lists->addAction(name, this, [this, name] { addItems(CoreClient::listItems(name).join(u'\n')); });
    ready->setMenu(lists);
    list->addWidget(ready, row, 0, 1, 2, Qt::AlignLeft);
    list->setColumnStretch(1, 1);
    list->setColumnMinimumWidth(0, BUTTONS);

    auto *file = new QVBoxLayout(page());
    file->setContentsMargins(0, 0, 0, 0);
    auto *line = new QHBoxLayout;
    m_path = new QLineEdit;
    m_path->setPlaceholderText(tr("A file of any size"));
    auto *choose = new QPushButton(tr("Choose…"));
    line->addWidget(m_path, 1);
    line->addWidget(choose);
    file->addLayout(line);
    file->addStretch();
    connect(choose, &QPushButton::clicked, this, [this] {
        const QString path = QFileDialog::getOpenFileName(this, tr("Payloads"));
        if (path.isEmpty())
            return;
        m_path->setText(path);
        emit changed();
    });

    auto *numbers = form(page());
    const int most = std::numeric_limits<int>::max();
    const auto large = [](qint64 value) {
        auto *edit = new QLineEdit(QString::number(value));
        edit->setValidator(new QRegularExpressionValidator(QRegularExpression(u"-?\\d{1,18}"_s), edit));
        edit->setMaximumWidth(190);
        return edit;
    };
    m_from = large(1);
    m_to = large(100);
    m_step = large(1);
    m_digits = number(0, 30, 0);
    m_digits->setSpecialValueText(tr("As many as needed"));
    m_digits->setMaximumWidth(190);
    numbers->addRow(tr("From"), m_from);
    numbers->addRow(tr("To"), m_to);
    numbers->addRow(tr("Step"), m_step);
    numbers->addRow(tr("Digits"), m_digits);

    auto *brute = form(page());
    m_alphabet = new QLineEdit(u"abcdefghijklmnopqrstuvwxyz0123456789"_s);
    m_alphabet->setFont(tokens().mono);
    m_min = number(1, 64, 1);
    m_max = number(1, 64, 4);
    brute->addRow(tr("Characters"), m_alphabet);
    brute->addRow(tr("Shortest"), m_min);
    brute->addRow(tr("Longest"), m_max);

    auto *null = form(page());
    m_count = number(1, most, 10);
    m_endless = new QCheckBox(tr("Until the attack is stopped"));
    null->addRow(tr("How often"), m_count);
    null->addRow(QString(), m_endless);
    connect(m_endless, &QCheckBox::toggled, m_count, &QWidget::setDisabled);

    connect(m_items, &QPlainTextEdit::textChanged, this, &PayloadPanel::changed);
    for (QLineEdit *edit : {m_path, m_alphabet, m_from, m_to, m_step})
        connect(edit, &QLineEdit::textEdited, this, &PayloadPanel::changed);
    for (QSpinBox *box : {m_digits, m_min, m_max, m_count})
        connect(box, &QSpinBox::valueChanged, this, &PayloadPanel::changed);
    connect(m_endless, &QCheckBox::toggled, this, &PayloadPanel::changed);
}

// Everything here can be undone in the text.
void PayloadPanel::replaceItems(const QString &text)
{
    QTextCursor cursor(m_items->document());
    cursor.select(QTextCursor::Document);
    cursor.insertText(text);
}

QString PayloadPanel::loadItems(const QString &path)
{
    QFile file(path);
    if (!file.open(QIODevice::ReadOnly))
        return tr("%1 cannot be read: %2").arg(path, file.errorString());
    if (file.size() > LARGEST_LIST)
        return tr("%1 is too large to be edited here. Choose the kind \"File, line by line\" for it, which takes files of any size.").arg(path);
    addItems(QString::fromUtf8(file.readAll()));
    return {};
}

void PayloadPanel::addItems(QString text)
{
    text.replace(u"\r\n"_s, u"\n"_s);
    if (text.endsWith(u'\n'))
        text.chop(1);
    if (text.isEmpty())
        return;
    QTextCursor cursor(m_items->document());
    cursor.movePosition(QTextCursor::End);
    if (!m_items->document()->isEmpty() && cursor.positionInBlock() > 0)
        text.prepend(u'\n');
    cursor.insertText(text);
}

// All lines that the selection touches, or the one with the cursor.
void PayloadPanel::removeItems()
{
    QTextCursor cursor = m_items->textCursor();
    const int from = cursor.selectionStart(), to = cursor.selectionEnd();
    cursor.setPosition(from);
    cursor.movePosition(QTextCursor::StartOfBlock);
    cursor.setPosition(to, QTextCursor::KeepAnchor);
    cursor.movePosition(QTextCursor::EndOfBlock, QTextCursor::KeepAnchor);
    // With the end of a line, so that no empty one stays.
    if (!cursor.movePosition(QTextCursor::NextCharacter, QTextCursor::KeepAnchor)) {
        const int end = cursor.position();
        cursor.setPosition(std::max(0, cursor.anchor() - 1));
        cursor.setPosition(end, QTextCursor::KeepAnchor);
    }
    cursor.removeSelectedText();
}

void PayloadPanel::makeSteps()
{
    m_steps = new QListWidget;
    m_steps->setObjectName(u"rules"_s);
    auto *grid = new QGridLayout;
    grid->setSpacing(6);
    int row = 0;
    const auto button = [&](const QString &name, const QString &id, auto run) {
        auto *button = new QPushButton(name);
        button->setObjectName(id);
        grid->addWidget(button, row++, 0);
        connect(button, &QPushButton::clicked, this, run);
        return button;
    };
    const auto told = [this](int row) {
        showSteps();
        m_steps->setCurrentRow(row);
        emit changed();
    };
    button(tr("Add"), u"addRule"_s, [this, told] {
        if (const auto step = RuleDialog::ask({}, this)) {
            m_stepList << *step;
            told(int(m_stepList.size()) - 1);
        }
    });
    const auto edit = [this, told] {
        const int row = m_steps->currentRow();
        if (row < 0)
            return;
        if (const auto step = RuleDialog::ask(m_stepList[row], this)) {
            m_stepList[row] = *step;
            told(row);
        }
    };
    m_editStep = button(tr("Edit"), u"editRule"_s, edit);
    m_removeStep = button(tr("Remove"), u"removeRule"_s, [this, told] {
        const int row = m_steps->currentRow();
        m_stepList.removeAt(row);
        told(std::min(row, int(m_stepList.size()) - 1));
    });
    const auto move = [this, told](int by) {
        const int row = m_steps->currentRow();
        m_stepList.swapItemsAt(row, row + by);
        told(row + by);
    };
    m_upStep = button(tr("Up"), u"ruleUp"_s, [move] { move(-1); });
    m_downStep = button(tr("Down"), u"ruleDown"_s, [move] { move(1); });
    m_steps->setMinimumHeight(100);
    grid->addWidget(m_steps, 0, 1, row, 1);
    grid->setColumnStretch(1, 1);
    grid->setColumnMinimumWidth(0, BUTTONS);
    qobject_cast<QVBoxLayout *>(layout())->addLayout(grid);
    connect(m_steps, &QListWidget::itemDoubleClicked, this, edit);
    connect(m_steps, &QListWidget::itemChanged, this, [this](const QListWidgetItem *item) {
        QJsonObject &step = m_stepList[m_steps->row(item)];
        if (item->checkState() == Qt::Checked)
            step.remove(u"off"_s);
        else
            step[u"off"_s] = true;
        emit changed();
    });
    connect(m_steps, &QListWidget::currentRowChanged, this, &PayloadPanel::updateButtons);
}

void PayloadPanel::updateButtons()
{
    const int row = m_steps->currentRow();
    m_editStep->setEnabled(row >= 0);
    m_removeStep->setEnabled(row >= 0);
    m_upStep->setEnabled(row > 0);
    m_downStep->setEnabled(row >= 0 && row + 1 < m_stepList.size());
}

void PayloadPanel::addHead(const QString &name, QWidget *widget)
{
    m_head->insertRow(0, name, widget);
}

void PayloadPanel::setRequestCount(const QString &text)
{
    m_requestCount->setText(text);
}

QString PayloadPanel::payloadCountText() const
{
    return m_payloadCount->text();
}

void PayloadPanel::showCount()
{
    QString error;
    const bool list = m_kind->currentIndex() == 0;
    const qint64 count = list ? (m_items->document()->isEmpty() ? 0 : m_items->blockCount()) : CoreClient::payloadCount(set(), &error);
    m_payloadCount->setText(!error.isEmpty() ? u"–"_s : count < 0 ? tr("Endless") : QLocale::c().toString(count));
}

QString PayloadPanel::describe(const QJsonObject &step)
{
    const QString kind = step[u"kind"_s].toString();
    if (kind == u"prefix"_s)
        return tr("Add prefix: %1").arg(step[u"text"_s].toString());
    if (kind == u"suffix"_s)
        return tr("Add suffix: %1").arg(step[u"text"_s].toString());
    if (kind == u"replace"_s)
        return tr("Replace %1 with %2").arg(step[u"pattern"_s].toString(), step[u"with"_s].toString());
    if (kind == u"upper"_s)
        return tr("Upper case");
    if (kind == u"lower"_s)
        return tr("Lower case");
    if (kind == u"encode"_s)
        return tr("Encode as %1").arg(RuleDialog::codecName(step[u"codec"_s].toString()));
    if (kind == u"decode"_s)
        return tr("Decode from %1").arg(RuleDialog::codecName(step[u"codec"_s].toString()));
    return tr("Hash: %1").arg(step[u"name"_s].toString());
}

void PayloadPanel::showSteps()
{
    const QSignalBlocker quiet(m_steps);
    m_steps->clear();
    for (const QJsonObject &step : std::as_const(m_stepList)) {
        auto *item = new QListWidgetItem(describe(step), m_steps);
        item->setFlags(item->flags() | Qt::ItemIsUserCheckable);
        item->setCheckState(step[u"off"_s].toBool() ? Qt::Unchecked : Qt::Checked);
    }
    updateButtons();
}

QJsonObject PayloadPanel::emptySet()
{
    return {{u"source"_s, QJsonObject{{u"kind"_s, u"list"_s}, {u"items"_s, QJsonArray()}}}, {u"steps"_s, QJsonArray()}, {u"encode"_s, SIGNS}};
}

QJsonObject PayloadPanel::set() const
{
    QJsonObject source{{u"kind"_s, KINDS[m_kind->currentIndex()]}};
    switch (m_kind->currentIndex()) {
    case 0: {
        const QString text = m_items->toPlainText();
        source[u"items"_s] = text.isEmpty() ? QJsonArray() : QJsonArray::fromStringList(text.split(u'\n'));
        break;
    }
    case 1:
        source[u"path"_s] = m_path->text();
        break;
    case 2:
        source[u"from"_s] = m_from->text().toLongLong();
        source[u"to"_s] = m_to->text().toLongLong();
        source[u"step"_s] = m_step->text().toLongLong();
        source[u"digits"_s] = m_digits->value();
        break;
    case 3:
        source[u"alphabet"_s] = m_alphabet->text();
        source[u"min"_s] = m_min->value();
        source[u"max"_s] = m_max->value();
        break;
    default:
        source[u"count"_s] = m_endless->isChecked() ? QJsonValue() : QJsonValue(m_count->value());
    }
    QJsonArray steps;
    for (const QJsonObject &step : m_stepList)
        steps << step;
    return {{u"source"_s, source}, {u"steps"_s, steps}, {u"encode"_s, m_encode->isChecked() ? m_signs->text() : QString()}};
}

void PayloadPanel::show(const QJsonObject &set)
{
    const QSignalBlocker quiet(this);
    const QJsonObject source = set[u"source"_s].toObject();
    const int kind = int(std::max<qsizetype>(0, KINDS.indexOf(source[u"kind"_s].toString())));
    m_kind->setCurrentIndex(kind);
    m_sources->setCurrentIndex(kind);
    if (kind == 0) {
        QStringList items;
        for (const QJsonValue &item : source[u"items"_s].toArray())
            items << item.toString();
        m_items->setPlainText(items.join(u'\n'));
    } else if (kind == 1) {
        m_path->setText(source[u"path"_s].toString());
    } else if (kind == 2) {
        m_from->setText(QString::number(source[u"from"_s].toInteger()));
        m_to->setText(QString::number(source[u"to"_s].toInteger()));
        m_step->setText(QString::number(source[u"step"_s].toInteger(1)));
        m_digits->setValue(source[u"digits"_s].toInt());
    } else if (kind == 3) {
        m_alphabet->setText(source[u"alphabet"_s].toString());
        m_min->setValue(source[u"min"_s].toInt(1));
        m_max->setValue(source[u"max"_s].toInt(1));
    } else {
        m_endless->setChecked(source[u"count"_s].isNull());
        m_count->setValue(source[u"count"_s].toInt(10));
    }
    m_stepList.clear();
    for (const QJsonValue &step : set[u"steps"_s].toArray())
        m_stepList << step.toObject();
    showSteps();
    const QString signs = set[u"encode"_s].toString();
    m_encode->setChecked(!signs.isEmpty());
    m_signs->setEnabled(!signs.isEmpty());
    m_signs->setText(signs.isEmpty() ? SIGNS : signs);
    showCount();
}

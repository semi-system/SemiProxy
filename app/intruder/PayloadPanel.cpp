#include "PayloadPanel.h"

#include "CoreClient.h"
#include "Tokens.h"

#include <QCheckBox>
#include <QComboBox>
#include <QFile>
#include <QFileDialog>
#include <QFormLayout>
#include <QHBoxLayout>
#include <QInputDialog>
#include <QJsonArray>
#include <QLabel>
#include <QLineEdit>
#include <QListWidget>
#include <QMenu>
#include <QPlainTextEdit>
#include <QPushButton>
#include <QScopedValueRollback>
#include <QSpinBox>
#include <QStackedWidget>
#include <QVBoxLayout>

using namespace Qt::StringLiterals;

// Those of Burp, and the space, which would end the target of a request.
static const QString SIGNS = u" ./\\=<>?+&*;:\"{}|^`#"_s;
static const QStringList KINDS{u"list"_s, u"file"_s, u"numbers"_s, u"brute"_s, u"null"_s};
static const QList<std::pair<QString, Codec>> CODECS{{u"url"_s, Codec::Url}, {u"urlall"_s, Codec::UrlAll}, {u"html"_s, Codec::Html},
                                                     {u"base64"_s, Codec::Base64}, {u"hex"_s, Codec::Hex}};

static QString codecName(const QString &codec)
{
    static const QHash<QString, QString> names{{u"url"_s, PayloadPanel::tr("URL")}, {u"urlall"_s, PayloadPanel::tr("URL, every character")},
                                               {u"html"_s, PayloadPanel::tr("HTML")}, {u"base64"_s, PayloadPanel::tr("Base64")},
                                               {u"hex"_s, PayloadPanel::tr("Hex")}};
    return names.value(codec, codec);
}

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
    : QWidget(parent), m_kind(new QComboBox), m_sources(new QStackedWidget), m_encode(new QCheckBox(tr("URL-encode these characters"))),
      m_signs(new QLineEdit)
{
    m_kind->addItems({tr("Simple list"), tr("File, line by line"), tr("Numbers"), tr("Brute force"), tr("Null payloads")});
    makeSources();
    m_signs->setFont(tokens().mono);

    auto *all = new QVBoxLayout(this);
    all->setContentsMargins(0, 0, 0, 0);
    all->setSpacing(tokens().gap);
    all->addWidget(m_kind);
    all->addWidget(m_sources);
    auto *processing = new QLabel(tr("Then each payload goes through"));
    processing->setForegroundRole(QPalette::PlaceholderText);
    all->addSpacing(4);
    all->addWidget(processing);
    makeSteps();
    all->addWidget(m_encode);
    all->addWidget(m_signs);

    connect(m_kind, &QComboBox::currentIndexChanged, this, [this](int kind) {
        m_sources->setCurrentIndex(kind);
        emit changed();
    });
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

    auto *list = new QVBoxLayout(page());
    list->setContentsMargins(0, 0, 0, 0);
    m_items = new QPlainTextEdit;
    m_items->setPlaceholderText(tr("One payload in every line"));
    m_items->setFont(tokens().mono);
    m_items->setFixedHeight(170);
    auto *load = new QPushButton(tr("Add from file…"));
    list->addWidget(m_items);
    list->addWidget(load, 0, Qt::AlignLeft);
    connect(load, &QPushButton::clicked, this, [this] {
        QFile file(QFileDialog::getOpenFileName(this, tr("Add payloads")));
        if (file.fileName().isEmpty() || !file.open(QIODevice::ReadOnly))
            return;
        QString text = QString::fromUtf8(file.readAll()).replace(u"\r\n"_s, u"\n"_s);
        if (text.endsWith(u'\n'))
            text.chop(1);
        const QString before = m_items->toPlainText();
        m_items->setPlainText(before.isEmpty() || before.endsWith(u'\n') ? before + text : before + u'\n' + text);
    });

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
    m_from = number(-most, most, 1);
    m_to = number(-most, most, 100);
    m_step = number(-most, most, 1);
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
    for (QLineEdit *edit : {m_path, m_alphabet})
        connect(edit, &QLineEdit::textEdited, this, &PayloadPanel::changed);
    for (QSpinBox *box : {m_from, m_to, m_step, m_digits, m_min, m_max, m_count})
        connect(box, &QSpinBox::valueChanged, this, &PayloadPanel::changed);
    connect(m_endless, &QCheckBox::toggled, this, &PayloadPanel::changed);
}

void PayloadPanel::makeSteps()
{
    m_steps = new QListWidget;
    m_steps->setFixedHeight(84);
    auto *add = new QPushButton(tr("Add step"));
    m_removeStep = new QPushButton(tr("Remove"));
    m_upStep = new QPushButton(tr("Up"));
    auto *menu = new QMenu(add);
    const auto text = [this](const QString &question) {
        bool fine = false;
        const QString answer = QInputDialog::getText(this, tr("Add step"), question, QLineEdit::Normal, {}, &fine);
        return fine ? std::optional(answer) : std::nullopt;
    };
    menu->addAction(tr("Prefix…"), this, [this, text] {
        if (const auto prefix = text(tr("Put before every payload")))
            addStep({{u"kind"_s, u"prefix"_s}, {u"text"_s, *prefix}});
    });
    menu->addAction(tr("Suffix…"), this, [this, text] {
        if (const auto suffix = text(tr("Put after every payload")))
            addStep({{u"kind"_s, u"suffix"_s}, {u"text"_s, *suffix}});
    });
    menu->addAction(tr("Replace…"), this, [this, text] {
        const auto pattern = text(tr("Regular expression to look for"));
        if (!pattern || pattern->isEmpty())
            return;
        if (const auto with = text(tr("Put in its place ($1 is the first group)")))
            addStep({{u"kind"_s, u"replace"_s}, {u"pattern"_s, *pattern}, {u"with"_s, *with}});
    });
    menu->addAction(tr("Upper case"), this, [this] { addStep({{u"kind"_s, u"upper"_s}}); });
    menu->addAction(tr("Lower case"), this, [this] { addStep({{u"kind"_s, u"lower"_s}}); });
    QMenu *encode = menu->addMenu(tr("Encode")), *decode = menu->addMenu(tr("Decode")), *hash = menu->addMenu(tr("Hash"));
    for (const auto &[name, codec] : CODECS) {
        encode->addAction(codecName(name), this, [this, name] { addStep({{u"kind"_s, u"encode"_s}, {u"codec"_s, name}}); });
        if (codec != Codec::UrlAll)
            decode->addAction(codecName(name), this, [this, name] { addStep({{u"kind"_s, u"decode"_s}, {u"codec"_s, name}}); });
    }
    for (const QString &name : CoreClient::hashNames())
        hash->addAction(name, this, [this, name] { addStep({{u"kind"_s, u"hash"_s}, {u"name"_s, name}}); });
    add->setMenu(menu);

    auto *buttons = new QHBoxLayout;
    buttons->addWidget(add);
    buttons->addWidget(m_removeStep);
    buttons->addWidget(m_upStep);
    buttons->addStretch();
    auto *all = qobject_cast<QVBoxLayout *>(layout());
    all->addWidget(m_steps);
    all->addLayout(buttons);
    connect(m_removeStep, &QPushButton::clicked, this, [this] {
        if (const int row = m_steps->currentRow(); row >= 0) {
            m_stepList.removeAt(row);
            showSteps();
            emit changed();
        }
    });
    connect(m_upStep, &QPushButton::clicked, this, [this] {
        if (const int row = m_steps->currentRow(); row > 0) {
            m_stepList.swapItemsAt(row, row - 1);
            showSteps();
            m_steps->setCurrentRow(row - 1);
            emit changed();
        }
    });
    connect(m_steps, &QListWidget::currentRowChanged, this, [this](int row) {
        m_removeStep->setEnabled(row >= 0);
        m_upStep->setEnabled(row > 0);
    });
}

QString PayloadPanel::describe(const QJsonObject &step)
{
    const QString kind = step[u"kind"_s].toString();
    if (kind == u"prefix"_s)
        return tr("Put %1 before it").arg(step[u"text"_s].toString());
    if (kind == u"suffix"_s)
        return tr("Put %1 after it").arg(step[u"text"_s].toString());
    if (kind == u"replace"_s)
        return tr("Replace %1 with %2").arg(step[u"pattern"_s].toString(), step[u"with"_s].toString());
    if (kind == u"upper"_s)
        return tr("Upper case");
    if (kind == u"lower"_s)
        return tr("Lower case");
    if (kind == u"encode"_s)
        return tr("Encode as %1").arg(codecName(step[u"codec"_s].toString()));
    if (kind == u"decode"_s)
        return tr("Decode from %1").arg(codecName(step[u"codec"_s].toString()));
    return tr("%1 of it").arg(step[u"name"_s].toString());
}

void PayloadPanel::addStep(const QJsonObject &step)
{
    m_stepList << step;
    showSteps();
    m_steps->setCurrentRow(int(m_stepList.size()) - 1);
    emit changed();
}

void PayloadPanel::showSteps()
{
    m_steps->clear();
    for (const QJsonObject &step : m_stepList)
        m_steps->addItem(describe(step));
    m_removeStep->setEnabled(false);
    m_upStep->setEnabled(false);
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
        source[u"from"_s] = m_from->value();
        source[u"to"_s] = m_to->value();
        source[u"step"_s] = m_step->value();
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
        m_from->setValue(source[u"from"_s].toInt());
        m_to->setValue(source[u"to"_s].toInt());
        m_step->setValue(source[u"step"_s].toInt(1));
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
}

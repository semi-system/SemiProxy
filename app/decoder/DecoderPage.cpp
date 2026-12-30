#include "DecoderPage.h"

#include "CoreClient.h"
#include "HexView.h"
#include "MessageEditor.h"
#include "Tokens.h"

#include <QHBoxLayout>
#include <QLabel>
#include <QLocale>
#include <QMenu>
#include <QPushButton>
#include <QScrollArea>
#include <QScrollBar>
#include <QStackedWidget>
#include <QTimer>
#include <QVBoxLayout>

using namespace Qt::StringLiterals;

// Something could be written in itself again and again.
static const int MOST_GUESSES = 10;

static const QList<std::pair<Codec, QString>> &codecs()
{
    static const QList<std::pair<Codec, QString>> all{
        {Codec::Url, DecoderPage::tr("URL")},       {Codec::Html, DecoderPage::tr("HTML")}, {Codec::Base64, DecoderPage::tr("Base64")},
        {Codec::Hex, DecoderPage::tr("ASCII hex")}, {Codec::Gzip, DecoderPage::tr("Gzip")},
    };
    return all;
}

QString DecoderStep::name() const
{
    if (kind == Hash)
        return DecoderPage::tr("%1 hash").arg(hash);
    if (codec == Codec::UrlAll)
        return DecoderPage::tr("Encoded as URL, every character");
    QString what;
    for (const auto &[other, name] : codecs())
        what = other == codec ? name : what;
    return kind == Decode ? DecoderPage::tr("Decoded as %1").arg(what) : DecoderPage::tr("Encoded as %1").arg(what);
}

QByteArray DecoderStep::apply(const QByteArray &bytes, QString *error) const
{
    switch (kind) {
    case Decode: return CoreClient::decode(codec, bytes, error);
    case Encode: return CoreClient::encode(codec, bytes);
    case Hash: return CoreClient::hash(hash, bytes).toLatin1();
    }
    return {};
}

DecoderBlock::DecoderBlock(const std::optional<DecoderStep> &step, QWidget *parent)
    : QWidget(parent), m_step(step), m_editor(new MessageEditor), m_hex(new HexView), m_stack(new QStackedWidget), m_asHex(new QPushButton(tr("Hex"))),
      m_problem(new QLabel), m_length(new QLabel)
{
    const Tokens &t = tokens();
    m_editor->setPlain();
    m_editor->setObjectName(u"text"_s);
    m_stack->addWidget(m_editor);
    m_stack->addWidget(m_hex);
    m_asHex->setObjectName(u"asHex"_s);
    m_asHex->setCheckable(true);
    m_problem->setTextFormat(Qt::PlainText);
    auto *title = new QLabel(step ? step->name() : tr("Text"));
    QFont bold = t.ui;
    bold.setWeight(QFont::DemiBold);
    title->setFont(bold);

    const auto menuButton = [this](const QString &name) {
        auto *button = new QPushButton(name);
        button->setMenu(new QMenu(button));
        return button;
    };
    QPushButton *decode = menuButton(tr("Decode as")), *encode = menuButton(tr("Encode as")), *hash = menuButton(tr("Hash"));
    const auto offer = [this](const QPushButton *button, const QString &name, const DecoderStep &step) {
        button->menu()->addAction(name, this, [this, step] { emit wanted(step); });
    };
    for (const auto &[codec, name] : codecs()) {
        offer(decode, name, {DecoderStep::Decode, codec, {}});
        offer(encode, name, {DecoderStep::Encode, codec, {}});
        if (codec == Codec::Url)
            offer(encode, tr("URL, every character"), {DecoderStep::Encode, Codec::UrlAll, {}});
    }
    for (const QString &name : CoreClient::hashNames())
        offer(hash, name, {DecoderStep::Hash, Codec::Url, name});
    auto *guess = new QPushButton(tr("Smart decode"));
    guess->setObjectName(u"guess"_s);
    guess->setToolTip(tr("Find out how this was encoded, and undo it"));

    auto *bar = new QHBoxLayout;
    bar->setContentsMargins(12, 7, 12, 7);
    bar->setSpacing(t.gap);
    bar->addWidget(title);
    bar->addWidget(m_length);
    bar->addWidget(m_problem, 1);
    for (QPushButton *button : {m_asHex, decode, encode, hash, guess})
        bar->addWidget(button);
    auto *all = new QVBoxLayout(this);
    all->setContentsMargins(0, 0, 0, 0);
    all->setSpacing(0);
    all->addLayout(bar);
    all->addWidget(m_stack, 1);
    setMinimumHeight(190);

    const auto recolor = [this] {
        QPalette dim, wrong;
        dim.setColor(QPalette::WindowText, tokens().dim);
        wrong.setColor(QPalette::WindowText, tokens().s5);
        m_length->setPalette(dim);
        m_problem->setPalette(wrong);
    };
    recolor();
    connect(themeNotifier(), &ThemeNotifier::changed, this, recolor);
    connect(guess, &QPushButton::clicked, this, &DecoderBlock::guessWanted);
    const auto showLength = [this] { m_length->setText(tr("%Ln bytes", nullptr, int(m_editor->bytes().size()))); };
    connect(m_editor, &MessageEditor::edited, this, [this, showLength] {
        showLength();
        emit edited();
    });
    connect(m_asHex, &QPushButton::toggled, this, [this](bool on) {
        m_hex->setBytes(bytes());
        m_stack->setCurrentIndex(on ? 1 : 0);
    });
    showLength();
}

void DecoderBlock::setBytes(const QByteArray &bytes, const QString &problem)
{
    m_editor->setBytes(bytes, true);
    m_hex->setBytes(bytes, true);
    m_length->setText(QLocale().toString(bytes.size()) + u' ' + (bytes.size() == 1 ? tr("byte") : tr("bytes")));
    m_problem->setText(problem);
}

void DecoderBlock::replace(const QByteArray &bytes)
{
    m_problem->clear();
    m_editor->send(SCI_SELECTALL);
    m_editor->replaceSelection(bytes);
    m_editor->send(SCI_SETEMPTYSELECTION);
    m_hex->setBytes(bytes);
}

QByteArray DecoderBlock::bytes() const
{
    return m_editor->bytes();
}

QString DecoderBlock::problemText() const
{
    return m_problem->text();
}

DecoderPage::DecoderPage(QWidget *parent) : QWidget(parent), m_column(new QVBoxLayout)
{
    auto *inside = new QWidget;
    inside->setLayout(m_column);
    m_column->setContentsMargins(0, 0, 0, 0);
    m_column->setSpacing(0);
    auto *scroll = new QScrollArea;
    scroll->setFrameShape(QFrame::NoFrame);
    scroll->setWidgetResizable(true);
    scroll->setWidget(inside);
    auto *all = new QVBoxLayout(this);
    all->setContentsMargins(0, 0, 0, 0);
    all->addWidget(scroll);
    // What was added last is what one wants to see.
    connect(scroll->verticalScrollBar(), &QScrollBar::rangeChanged, this, [scroll](int, int end) { scroll->verticalScrollBar()->setValue(end); });
    append({});
}

void DecoderPage::setInput(const QByteArray &bytes)
{
    cut(1);
    m_blocks.first()->replace(bytes);
}

void DecoderPage::add(int after, const DecoderStep &step)
{
    cut(after + 1);
    append(step);
    update(after + 1);
}

void DecoderPage::guess(int after)
{
    cut(after + 1);
    for (int i = 0; i < MOST_GUESSES; ++i) {
        Codec codec = Codec::Url;
        QString nothing;
        CoreClient::guess(m_blocks.last()->bytes(), &codec, &nothing);
        if (!nothing.isEmpty()) {
            if (i == 0)
                m_blocks.last()->setBytes(m_blocks.last()->bytes(), nothing);
            return;
        }
        add(int(m_blocks.size()) - 1, {DecoderStep::Decode, codec, {}});
    }
}

void DecoderPage::cut(int from)
{
    while (m_blocks.size() > from) {
        DecoderBlock *block = m_blocks.takeLast();
        block->hide(); // It may be the one that has asked for this.
        m_column->removeWidget(block);
        block->deleteLater();
    }
}

void DecoderPage::append(const std::optional<DecoderStep> &step)
{
    auto *block = new DecoderBlock(step);
    const int at = int(m_blocks.size());
    m_blocks << block;
    m_column->addWidget(block, 1);
    connect(block, &DecoderBlock::wanted, this, [this, at](const DecoderStep &step) { add(at, step); });
    connect(block, &DecoderBlock::guessWanted, this, [this, at] { guess(at); });
    connect(block, &DecoderBlock::edited, this, [this, at] { update(at + 1); });
}

void DecoderPage::update(int from)
{
    for (int i = std::max(1, from); i < m_blocks.size(); ++i) {
        QString error;
        const QByteArray bytes = m_blocks[i]->step()->apply(m_blocks[i - 1]->bytes(), &error);
        m_blocks[i]->setBytes(bytes, error);
    }
}

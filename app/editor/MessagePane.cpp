#include "MessagePane.h"

#include "CoreClient.h"
#include "Handover.h"
#include "HexView.h"
#include "MessageEditor.h"
#include "Tokens.h"

#include <QButtonGroup>
#include <QHBoxLayout>
#include <QLabel>
#include <QLineEdit>
#include <QMenu>
#include <QPushButton>
#include <QShortcut>
#include <QStackedWidget>
#include <QVBoxLayout>

using namespace Qt::StringLiterals;

static QPushButton *choice(const QString &text)
{
    auto *button = new QPushButton(text);
    button->setCheckable(true);
    button->setProperty("flat", true);
    return button;
}

MessagePane::MessagePane(const QString &title, Use use, QWidget *parent)
    : QWidget(parent), m_use(use), m_view(use == Editor ? Raw : Pretty), m_editor(new MessageEditor), m_hex(new HexView),
      m_stack(new QStackedWidget), m_buttons(new QButtonGroup(this)), m_versionButtons(new QButtonGroup(this)),
      m_original(choice(tr("Original"))), m_edited(choice(tr("Edited"))), m_note(new QLabel), m_searchBar(new QWidget),
      m_searchText(new QLineEdit)
{
    const Tokens &t = tokens();
    auto *header = new QHBoxLayout;
    header->setContentsMargins(12, 5, 8, 5);
    header->setSpacing(2);
    auto *name = new QLabel(title);
    name->setTextFormat(Qt::PlainText);
    m_note->setTextFormat(Qt::PlainText); // A server has a say in it.
    QFont bold = t.ui;
    bold.setWeight(QFont::DemiBold);
    name->setFont(bold);
    header->addWidget(name);
    header->addSpacing(t.gap);
    for (const auto &[view, text] : {std::pair(Pretty, tr("Pretty")), std::pair(Raw, tr("Raw")), std::pair(Hex, tr("Hex"))}) {
        QPushButton *button = choice(text);
        m_buttons->addButton(button, view);
        header->addWidget(button);
        button->setVisible(use == Viewer || view != Pretty);
    }
    m_buttons->button(m_view)->setChecked(true);
    header->addSpacing(t.gap);
    m_original->setObjectName(u"original"_s);
    m_edited->setObjectName(u"edited"_s);
    for (QPushButton *button : {m_original, m_edited}) {
        m_versionButtons->addButton(button, button == m_edited);
        header->addWidget(button);
        button->hide();
    }
    header->addStretch();
    header->addWidget(m_note);

    m_editor->setReadOnly(use == Viewer);
    m_editor->setContextMenuPolicy(Qt::CustomContextMenu);
    m_stack->addWidget(m_editor);
    m_stack->addWidget(m_hex);

    auto *bar = new QHBoxLayout(m_searchBar);
    bar->setContentsMargins(8, 5, 8, 5);
    m_searchText->setPlaceholderText(tr("Find in this message"));
    auto *previous = new QPushButton(tr("Previous")), *next = new QPushButton(tr("Next")), *close = new QPushButton(tr("Close"));
    close->setProperty("flat", true);
    bar->addWidget(m_searchText, 1);
    for (QPushButton *button : {previous, next, close})
        bar->addWidget(button);
    m_searchBar->hide();

    auto *all = new QVBoxLayout(this);
    all->setContentsMargins(0, 0, 0, 0);
    all->setSpacing(0);
    all->addLayout(header);
    all->addWidget(m_stack, 1);
    all->addWidget(m_searchBar);

    const auto colorNote = [this] {
        QPalette palette;
        palette.setColor(QPalette::WindowText, tokens().s4);
        m_note->setPalette(palette);
    };
    colorNote();
    connect(themeNotifier(), &ThemeNotifier::changed, this, colorNote);
    connect(m_buttons, &QButtonGroup::idClicked, this, [this](int view) { setView(View(view)); });
    connect(m_versionButtons, &QButtonGroup::idClicked, this, [this](int edited) { emit versionChosen(edited); });
    connect(m_editor, &MessageEditor::edited, this, &MessagePane::changed);
    connect(m_editor, &QWidget::customContextMenuRequested, this, &MessagePane::openMenu);
    connect(next, &QPushButton::clicked, this, [this] { search(true); });
    connect(previous, &QPushButton::clicked, this, [this] { search(false); });
    connect(m_searchText, &QLineEdit::returnPressed, this, [this] { search(true); });
    connect(close, &QPushButton::clicked, m_searchBar, &QWidget::hide);

    const auto shortcut = [this](QKeyCombination key, QWidget *where, auto run) {
        auto *shortcut = new QShortcut(key, where, nullptr, nullptr, Qt::WidgetWithChildrenShortcut);
        connect(shortcut, &QShortcut::activated, this, run);
    };
    shortcut(Qt::CTRL | Qt::Key_S, this, [this] { openSearch(); });
    shortcut(QKeyCombination(Qt::Key_Escape), m_searchBar, [this] {
        m_searchBar->hide();
        m_editor->setFocus();
    });
    if (use == Editor) {
        shortcut(Qt::CTRL | Qt::Key_U, m_editor, [this] { convert(Codec::Url, true); });
        shortcut(Qt::CTRL | Qt::SHIFT | Qt::Key_U, m_editor, [this] { convert(Codec::Url, false); });
        shortcut(Qt::CTRL | Qt::Key_B, m_editor, [this] { convert(Codec::Base64, true); });
        shortcut(Qt::CTRL | Qt::SHIFT | Qt::Key_B, m_editor, [this] { convert(Codec::Base64, false); });
    }
}

void MessagePane::setMessage(const MessageView &message, Which which)
{
    m_message = message;
    m_note->setText(message.note);
    refresh(which == SameMessage);
}

void MessagePane::clear()
{
    setMessage({});
    setVersions(false);
}

QByteArray MessagePane::bytes() const
{
    return m_use == Editor ? m_editor->bytes() : m_message.head + m_message.body;
}

void MessagePane::setView(View view)
{
    if (m_use == Editor && m_view != Hex) {
        // What was typed must not be lost on the way.
        m_message.head = m_editor->bytes();
        m_message.body.clear();
    }
    m_view = view;
    m_buttons->button(view)->setChecked(true);
    refresh(m_use == Editor);
}

QString MessagePane::noteText() const
{
    return m_note->text();
}

void MessagePane::setVersions(bool there, bool editedShown)
{
    m_original->setVisible(there);
    m_edited->setVisible(there);
    (editedShown ? m_edited : m_original)->setChecked(true);
}

bool MessagePane::hasVersions() const
{
    return !m_edited->isHidden();
}

void MessagePane::refresh(bool keepPlace)
{
    if (m_view == Hex) {
        // What is sent always comes from the editor, whatever is shown.
        if (m_use == Editor)
            m_editor->setBytes(m_message.head + m_message.body, keepPlace);
        m_hex->setBytes(m_message.head + m_message.body, keepPlace);
        m_stack->setCurrentWidget(m_hex);
    } else {
        m_editor->setBytes(m_message.head + (m_view == Pretty ? m_message.pretty : m_message.body), keepPlace);
        m_stack->setCurrentWidget(m_editor);
    }
}

void MessagePane::openSearch()
{
    if (m_view == Hex)
        setView(Raw);
    m_searchBar->show();
    m_searchText->setFocus();
    m_searchText->selectAll();
}

void MessagePane::search(bool forward)
{
    const bool wrong = !m_searchText->text().isEmpty() && !m_editor->find(m_searchText->text().toUtf8(), forward);
    m_searchText->setProperty("wrong", wrong);
    m_searchText->update();
}

void MessagePane::convert(Codec codec, bool encode)
{
    const QByteArray chosen = m_editor->selection();
    if (chosen.isEmpty())
        return;
    QString error;
    const QByteArray converted = encode ? CoreClient::encode(codec, chosen) : CoreClient::decode(codec, chosen, &error);
    m_note->setText(error);
    if (error.isEmpty())
        m_editor->replaceSelection(converted);
}

void MessagePane::openMenu(const QPoint &place)
{
    QMenu menu;
    emit menuWanted(&menu);
    const bool chosen = !m_editor->selection().isEmpty();
    // What is chosen, or otherwise everything as it is shown.
    const QByteArray shown = chosen ? m_editor->selection() : m_editor->bytes();
    menu.addAction(tr("Send to Comparer"), this, [shown] { emit handover()->toComparer(shown); })->setEnabled(!shown.isEmpty());
    menu.addAction(tr("Send to Decoder"), this, [shown] { emit handover()->toDecoder(shown); })->setEnabled(!shown.isEmpty());
    menu.addSeparator();
    if (m_use == Editor) {
        QMenu *change = menu.addMenu(tr("Convert selection"));
        change->setEnabled(chosen);
        const auto add = [&](const QString &name, Codec codec, bool encode, const QString &key = {}) {
            change->addAction(key.isEmpty() ? name : name + u'\t' + key, this, [this, codec, encode] { convert(codec, encode); });
        };
        add(tr("URL-encode"), Codec::Url, true, tr("Ctrl+U"));
        add(tr("URL-encode every character"), Codec::UrlAll, true);
        add(tr("URL-decode"), Codec::Url, false, tr("Ctrl+Shift+U"));
        change->addSeparator();
        add(tr("Base64-encode"), Codec::Base64, true, tr("Ctrl+B"));
        add(tr("Base64-decode"), Codec::Base64, false, tr("Ctrl+Shift+B"));
        change->addSeparator();
        add(tr("HTML-encode"), Codec::Html, true);
        add(tr("HTML-decode"), Codec::Html, false);
        change->addSeparator();
        add(tr("Hex-encode"), Codec::Hex, true);
        add(tr("Hex-decode"), Codec::Hex, false);
        menu.addSeparator();
        menu.addAction(tr("Undo") + u'\t' + tr("Ctrl+Z"), m_editor, &MessageEditor::undo);
        menu.addAction(tr("Cut") + u'\t' + tr("Ctrl+X"), this, [this] { m_editor->send(SCI_CUT); })->setEnabled(chosen);
    }
    menu.addAction(tr("Copy") + u'\t' + tr("Ctrl+C"), this, [this] { m_editor->send(SCI_COPY); })->setEnabled(chosen);
    if (m_use == Editor)
        menu.addAction(tr("Paste") + u'\t' + tr("Ctrl+V"), this, [this] { m_editor->send(SCI_PASTE); });
    menu.addAction(tr("Select all") + u'\t' + tr("Ctrl+A"), this, [this] { m_editor->send(SCI_SELECTALL); });
    menu.addSeparator();
    menu.addAction(tr("Find…") + u'\t' + tr("Ctrl+S"), this, &MessagePane::openSearch);
    menu.exec(m_editor->mapToGlobal(place));
}

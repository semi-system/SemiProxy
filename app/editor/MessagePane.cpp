#include "MessagePane.h"

#include "HexView.h"
#include "MessageEditor.h"
#include "Tokens.h"

#include <QButtonGroup>
#include <QHBoxLayout>
#include <QLabel>
#include <QLineEdit>
#include <QPushButton>
#include <QShortcut>
#include <QStackedWidget>
#include <QStyle>
#include <QVBoxLayout>

using namespace Qt::StringLiterals;

MessagePane::MessagePane(const QString &title, QWidget *parent)
    : QWidget(parent), m_editor(new MessageEditor), m_hex(new HexView), m_stack(new QStackedWidget), m_buttons(new QButtonGroup(this)),
      m_note(new QLabel), m_searchBar(new QWidget), m_searchText(new QLineEdit)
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
        auto *button = new QPushButton(text);
        button->setCheckable(true);
        button->setProperty("flat", true);
        m_buttons->addButton(button, view);
        header->addWidget(button);
    }
    m_buttons->button(m_view)->setChecked(true);
    header->addStretch();
    header->addWidget(m_note);

    m_editor->setReadOnly(true);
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
    connect(next, &QPushButton::clicked, this, [this] { search(true); });
    connect(previous, &QPushButton::clicked, this, [this] { search(false); });
    connect(m_searchText, &QLineEdit::returnPressed, this, [this] { search(true); });
    connect(close, &QPushButton::clicked, m_searchBar, &QWidget::hide);
    auto *open = new QShortcut(QKeySequence(Qt::CTRL | Qt::Key_S), this, nullptr, nullptr, Qt::WidgetWithChildrenShortcut);
    connect(open, &QShortcut::activated, this, [this] {
        if (m_view == Hex)
            setView(Raw);
        m_searchBar->show();
        m_searchText->setFocus();
        m_searchText->selectAll();
    });
    auto *leave = new QShortcut(QKeySequence(Qt::Key_Escape), m_searchBar, nullptr, nullptr, Qt::WidgetWithChildrenShortcut);
    connect(leave, &QShortcut::activated, this, [this] {
        m_searchBar->hide();
        m_editor->setFocus();
    });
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
}

void MessagePane::setView(View view)
{
    m_view = view;
    m_buttons->button(view)->setChecked(true);
    refresh();
}

QString MessagePane::noteText() const
{
    return m_note->text();
}

void MessagePane::refresh(bool keepPlace)
{
    if (m_view == Hex) {
        m_hex->setBytes(m_message.head + m_message.body, keepPlace);
        m_stack->setCurrentWidget(m_hex);
    } else {
        m_editor->setBytes(m_message.head + (m_view == Pretty ? m_message.pretty : m_message.body), keepPlace);
        m_stack->setCurrentWidget(m_editor);
    }
}

void MessagePane::search(bool forward)
{
    const bool wrong = !m_searchText->text().isEmpty() && !m_editor->find(m_searchText->text().toUtf8(), forward);
    m_searchText->setProperty("wrong", wrong);
    m_searchText->update();
}

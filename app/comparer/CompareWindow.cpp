#include "CompareWindow.h"

#include "CoreClient.h"
#include "MessageEditor.h"
#include "Tokens.h"

#include <QCheckBox>
#include <QHBoxLayout>
#include <QLabel>
#include <QLocale>
#include <QPainter>
#include <QPushButton>
#include <QScopedValueRollback>
#include <QSplitter>
#include <QVBoxLayout>

using namespace Qt::StringLiterals;

CompareWindow::CompareWindow(CoreClient *core, const Side &left, const Side &right, bool words, QWidget *parent)
    : QWidget(parent, Qt::Window), m_left(new MessageEditor), m_right(new MessageEditor), m_status(new QLabel(tr("Comparing…"))),
      m_previous(new QPushButton(tr("Previous"))), m_next(new QPushButton(tr("Next"))), m_together(new QCheckBox(tr("Scroll together")))
{
    setAttribute(Qt::WA_DeleteOnClose);
    setWindowTitle(words ? tr("%1 and %2, by words").arg(left.name, right.name) : tr("%1 and %2, by bytes").arg(left.name, right.name));
    resize(1100, 720);
    const Tokens &t = tokens();

    auto *split = new QSplitter;
    split->setChildrenCollapsible(false);
    for (const auto &[editor, side] : {std::pair(m_left, left), std::pair(m_right, right)}) {
        auto *name = new QLabel(tr("%1, %2 bytes").arg(side.name, QLocale().toString(side.bytes.size())));
        name->setContentsMargins(12, 8, 12, 8);
        QFont bold = t.ui;
        bold.setWeight(QFont::DemiBold);
        name->setFont(bold);
        auto *half = new QWidget;
        auto *column = new QVBoxLayout(half);
        column->setContentsMargins(0, 0, 0, 0);
        column->setSpacing(0);
        column->addWidget(name);
        column->addWidget(editor, 1);
        split->addWidget(half);
        editor->setBytes(side.bytes);
        editor->setReadOnly(true);
    }

    auto *bar = new QHBoxLayout;
    bar->setContentsMargins(12, 8, 12, 8);
    bar->setSpacing(t.gap);
    m_previous->setObjectName(u"previous"_s);
    m_next->setObjectName(u"next"_s);
    bar->addWidget(m_previous);
    bar->addWidget(m_next);
    bar->addWidget(m_status);
    bar->addStretch();
    for (const auto &[kind, text] : {std::pair(MessageEditor::Changed, tr("Changed")), std::pair(MessageEditor::Removed, tr("Only on the left")),
                                     std::pair(MessageEditor::Added, tr("Only on the right"))}) {
        auto *sample = new QLabel;
        const auto paint = [sample, kind] {
            QPixmap pixmap(12, 12);
            pixmap.fill(MessageEditor::markColor(kind));
            sample->setPixmap(pixmap);
        };
        paint();
        connect(themeNotifier(), &ThemeNotifier::changed, sample, paint);
        bar->addWidget(sample);
        bar->addWidget(new QLabel(text));
        bar->addSpacing(t.gap);
    }
    m_together->setChecked(true);
    bar->addWidget(m_together);

    auto *all = new QVBoxLayout(this);
    all->setContentsMargins(0, 0, 0, 0);
    all->setSpacing(0);
    all->addWidget(split, 1);
    all->addLayout(bar);

    m_previous->setEnabled(false);
    m_next->setEnabled(false);
    connect(m_previous, &QPushButton::clicked, this, [this] { go(false); });
    connect(m_next, &QPushButton::clicked, this, [this] { go(true); });
    connect(m_left, &ScintillaEditBase::verticalScrolled, this, [this] { follow(m_left, m_right); });
    connect(m_right, &ScintillaEditBase::verticalScrolled, this, [this] { follow(m_right, m_left); });
    connect(core, &CoreClient::compared, this, [this](quint64 request, const QList<CompareSpan> &spans) {
        if (request == m_request)
            showSpans(spans);
    });
    connect(core, &CoreClient::failed, this, [this](quint64 request, const QString &text) {
        if (request == m_request)
            m_status->setText(text);
    });
    m_request = core->compare(left.bytes, right.bytes, words);
}

QString CompareWindow::statusText() const
{
    return m_status->text();
}

void CompareWindow::showSpans(const QList<CompareSpan> &spans)
{
    m_spans = spans;
    QList<MessageEditor::Mark> left, right;
    CompareSpan before;
    for (int i = 0; i < spans.size(); ++i) {
        const CompareSpan &span = spans[i];
        if (span.kind != CompareSpan::Same) {
            m_different << i;
            const auto kind = span.kind == CompareSpan::Changed   ? MessageEditor::Changed
                              : span.kind == CompareSpan::Removed ? MessageEditor::Removed
                                                                  : MessageEditor::Added;
            if (span.leftEnd > before.leftEnd)
                left.append({before.leftEnd, span.leftEnd, kind});
            if (span.rightEnd > before.rightEnd)
                right.append({before.rightEnd, span.rightEnd, kind});
        }
        before = span;
    }
    m_left->setMarks(left);
    m_right->setMarks(right);
    const qsizetype count = m_different.size();
    m_status->setText(count == 0 ? tr("They are the same") : count == 1 ? tr("1 difference") : tr("%1 differences").arg(QLocale().toString(count)));
    m_previous->setEnabled(count > 0);
    m_next->setEnabled(count > 0);
    if (count > 0)
        go(true);
}

void CompareWindow::go(bool forward)
{
    const int count = int(m_different.size());
    if (count == 0)
        return;
    m_current = m_current < 0 ? 0 : (m_current + (forward ? 1 : count - 1)) % count;
    const int at = m_different[m_current];
    const CompareSpan span = m_spans[at], before = at > 0 ? m_spans[at - 1] : CompareSpan{};
    const QScopedValueRollback following(m_following, true);
    m_left->choose(before.leftEnd, span.leftEnd);
    m_right->choose(before.rightEnd, span.rightEnd);
}

qsizetype CompareWindow::across(qsizetype position, bool fromLeft) const
{
    const auto end = [](const CompareSpan &span, bool left) { return left ? span.leftEnd : span.rightEnd; };
    const auto found = std::ranges::upper_bound(m_spans, position, {}, [&](const CompareSpan &span) { return end(span, fromLeft); });
    if (found == m_spans.end())
        return m_spans.isEmpty() ? position : end(m_spans.last(), !fromLeft);
    const CompareSpan before = found == m_spans.begin() ? CompareSpan{} : *std::prev(found);
    return std::min(end(before, !fromLeft) + position - end(before, fromLeft), end(*found, !fromLeft));
}

// What is at the top on one side comes to the top on the other one as well.
void CompareWindow::follow(MessageEditor *moved, MessageEditor *other)
{
    if (m_following || !m_together->isChecked() || m_spans.isEmpty())
        return;
    const QScopedValueRollback following(m_following, true);
    other->setTop(across(moved->top(), moved == m_left));
}

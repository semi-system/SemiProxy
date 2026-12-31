#include "HexView.h"

#include "Tokens.h"

#include <QPainter>
#include <QScrollBar>

using namespace Qt::StringLiterals;

static const int COLUMNS = 16;
static const int EDGE = 12;

HexView::HexView(QWidget *parent) : QAbstractScrollArea(parent)
{
    setFocusPolicy(Qt::StrongFocus);
    connect(themeNotifier(), &ThemeNotifier::changed, this, [this] {
        fitScrollBars();
        viewport()->update();
    });
}

void HexView::setBytes(const QByteArray &bytes, bool keepPlace)
{
    m_bytes = bytes;
    fitScrollBars();
    if (!keepPlace)
        verticalScrollBar()->setValue(0);
    viewport()->update();
}

QString HexView::lineOf(const QByteArray &bytes, qsizetype line)
{
    const QByteArrayView part = QByteArrayView(bytes).sliced(line * COLUMNS).first(std::min<qsizetype>(COLUMNS, bytes.size() - line * COLUMNS));
    QString numbers, text;
    for (qsizetype i = 0; i < part.size(); ++i) {
        const uchar value = uchar(part[i]);
        if (i > 0)
            numbers += i == COLUMNS / 2 ? u"  "_s : u" "_s;
        numbers += u"%1"_s.arg(value, 2, 16, u'0');
        text += value >= 0x20 && value < 0x7f ? QChar(value) : u'.';
    }
    return u"%1  %2  %3"_s.arg(line * COLUMNS, 8, 16, u'0').arg(numbers, -(COLUMNS * 3)).arg(text);
}

int HexView::lineHeight() const
{
    return QFontMetrics(tokens().mono).height() + 4;
}

void HexView::fitScrollBars()
{
    const qsizetype lines = (m_bytes.size() + COLUMNS - 1) / COLUMNS;
    const int page = viewport()->height() / lineHeight();
    verticalScrollBar()->setPageStep(page);
    verticalScrollBar()->setRange(0, int(std::max<qsizetype>(0, lines - page)));
    const int width = QFontMetrics(tokens().mono).horizontalAdvance(u'0') * (8 + 2 + COLUMNS * 3 + 2 + COLUMNS) + 2 * EDGE;
    horizontalScrollBar()->setPageStep(viewport()->width());
    horizontalScrollBar()->setRange(0, std::max(0, width - viewport()->width()));
}

void HexView::resizeEvent(QResizeEvent *)
{
    fitScrollBars();
}

void HexView::paintEvent(QPaintEvent *)
{
    QPainter painter(viewport());
    painter.fillRect(viewport()->rect(), tokens().panel);
    painter.setPen(tokens().ink);
    painter.setFont(tokens().mono);
    const int height = lineHeight();
    const qsizetype lines = (m_bytes.size() + COLUMNS - 1) / COLUMNS;
    for (qsizetype line = verticalScrollBar()->value(), y = 4; line < lines && y < viewport()->height(); ++line, y += height)
        painter.drawText(QRect(EDGE - horizontalScrollBar()->value(), int(y), 10'000, height), Qt::AlignVCenter, lineOf(m_bytes, line));
}

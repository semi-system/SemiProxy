#include "MessageEditor.h"

#include "Tokens.h"

#include <QContextMenuEvent>
#include <QMenu>
#include <QScopedValueRollback>

#include <algorithm>
#include <utility>

using namespace Qt::StringLiterals;

// Laying out a line takes time for all of it, however little can be seen.
static const qsizetype LONG_LINE = 1 << 20;
static const qsizetype LONGEST_HEAD = 1 << 20;

// Below 8 they belong to the library.
static const int FIRST_MARK = 8;

static int bgr(const QColor &color)
{
    return color.red() | color.green() << 8 | color.blue() << 16;
}

static sptr_t opaque(const QColor &color)
{
    return sptr_t(quint32(bgr(color)) | 0xff000000u);
}

MessageEditor::MessageEditor(QWidget *parent) : ScintillaEditBase(parent)
{
    send(SCI_SETCODEPAGE, SC_CP_UTF8);
    send(SCI_SETEOLMODE, SC_EOL_CRLF);
    send(SCI_SETPASTECONVERTENDINGS, 0);
    send(SCI_SETLAYOUTTHREADS, 4);
    send(SCI_SETLAYOUTCACHE, SC_CACHE_PAGE);
    send(SCI_SETSCROLLWIDTHTRACKING, 1);
    send(SCI_SETSCROLLWIDTH, 1);
    send(SCI_USEPOPUP, SC_POPUP_NEVER);
    send(SCI_SETMARGINS, 1);
    send(SCI_SETMARGINTYPEN, 0, SC_MARGIN_NUMBER);
    send(SCI_SETMARGINLEFT, 0, 10);
    send(SCI_SETEXTRAASCENT, 2);
    send(SCI_SETEXTRADESCENT, 2);
    send(SCI_SETCARETWIDTH, 2);
    // These would double, delete or swap lines, where people expect a command of the application.
    for (const int key : {'D', 'L', 'T', 'U', 'R', 'I', 'S', 'F'}) {
        send(SCI_CLEARCMDKEY, key | SCMOD_CTRL << 16);
        send(SCI_CLEARCMDKEY, key | (SCMOD_CTRL | SCMOD_SHIFT) << 16);
    }

    applyColors();
    connect(themeNotifier(), &ThemeNotifier::changed, this, &MessageEditor::applyColors);
    connect(this, &ScintillaEditBase::styleNeeded, this, [this](Scintilla::Position end) { colorize(end); });
    connect(this, &ScintillaEditBase::linesAdded, this, &MessageEditor::fitMargin);
    connect(this, &ScintillaEditBase::modified, this, [this](Scintilla::ModificationFlags type, Scintilla::Position position) {
        const auto text = Scintilla::ModificationFlags::InsertText | Scintilla::ModificationFlags::DeleteText;
        if ((int(type) & int(text)) && (m_bodyStart < 0 || position <= m_bodyStart))
            m_bodyStart = -1;
        if ((int(type) & int(text)) && !m_loading)
            emit edited();
        // Marks cannot be set while the text is changing.
        if ((int(type) & int(text)) && !m_sign.isEmpty() && !std::exchange(m_marking, true))
            QMetaObject::invokeMethod(this, &MessageEditor::markPositions, Qt::QueuedConnection);
    });
}

void MessageEditor::applyColors()
{
    const Tokens &t = tokens();
    const QByteArray family = t.mono.family().toUtf8();
    send(SCI_STYLESETFORE, STYLE_DEFAULT, bgr(t.ink));
    send(SCI_STYLESETBACK, STYLE_DEFAULT, bgr(t.panel));
    sends(SCI_STYLESETFONT, STYLE_DEFAULT, family.constData());
    send(SCI_STYLESETSIZEFRACTIONAL, STYLE_DEFAULT, qRound(t.mono.pixelSize() * 72.0 / logicalDpiY() * SC_FONT_SIZE_MULTIPLIER));
    // Text need not be measured then, which takes seconds for a line of some megabytes.
    send(SCI_STYLESETCHECKMONOSPACED, STYLE_DEFAULT, 1);
    send(SCI_STYLECLEARALL);
    send(SCI_STYLESETBOLD, Start, 1);
    colorStart();
    send(SCI_STYLESETFORE, Name, bgr(t.key));
    send(SCI_STYLESETFORE, String, bgr(t.str));
    send(SCI_STYLESETFORE, Number, bgr(t.num));
    send(SCI_STYLESETFORE, STYLE_LINENUMBER, bgr(t.dim));
    send(SCI_STYLESETBACK, STYLE_LINENUMBER, bgr(t.panel)); // It is gray after clearing.
    send(SCI_STYLESETFORE, STYLE_CONTROLCHAR, bgr(t.dim));
    for (const int element : {SC_ELEMENT_SELECTION_BACK, SC_ELEMENT_SELECTION_INACTIVE_BACK, SC_ELEMENT_SELECTION_ADDITIONAL_BACK})
        send(SCI_SETELEMENTCOLOUR, element, opaque(t.sel));
    send(SCI_SETELEMENTCOLOUR, SC_ELEMENT_CARET, opaque(t.ink));
    for (const MarkKind kind : {Changed, Removed, Added, Position}) {
        const int indicator = FIRST_MARK + kind;
        send(SCI_INDICSETSTYLE, indicator, INDIC_FULLBOX);
        send(SCI_INDICSETUNDER, indicator, 1);
        send(SCI_INDICSETFORE, indicator, bgr(markColor(kind)));
        send(SCI_INDICSETALPHA, indicator, 255);
        send(SCI_INDICSETOUTLINEALPHA, indicator, 255);
    }
    fitMargin();
}

void MessageEditor::fitMargin()
{
    const QByteArray widest(std::max<qsizetype>(3, QByteArray::number(qlonglong(send(SCI_GETLINECOUNT))).size()), '9');
    const sptr_t width = sends(SCI_TEXTWIDTH, STYLE_LINENUMBER, widest.constData()) + 12;
    if (send(SCI_GETMARGINWIDTHN, 0) != width)
        send(SCI_SETMARGINWIDTHN, 0, width);
}

void MessageEditor::setBytes(const QByteArray &bytes, bool keepPlace)
{
    const QByteArrayView shown = view(0, send(SCI_GETLENGTH));
    if (keepPlace && shown == bytes)
        return;
    const sptr_t line = send(SCI_GETFIRSTVISIBLELINE), anchor = send(SCI_GETANCHOR), caret = send(SCI_GETCURRENTPOS);
    // What is there already need not be laid out again.
    const bool grown = keepPlace && !shown.isEmpty() && bytes.startsWith(shown);
    const qsizetype from = grown ? shown.size() : 0;

    qsizetype longest = 0;
    for (qsizetype start = 0; start < bytes.size();) {
        const qsizetype end = bytes.indexOf('\n', start);
        const qsizetype next = end < 0 ? bytes.size() : end + 1;
        longest = std::max(longest, next - start);
        start = next;
    }

    const QScopedValueRollback loading(m_loading, true);
    const bool readOnly = send(SCI_GETREADONLY);
    send(SCI_SETREADONLY, 0);
    send(SCI_SETUNDOCOLLECTION, 0);
    if (!grown)
        send(SCI_CLEARALL);
    send(SCI_SETWRAPMODE, longest > LONG_LINE ? SC_WRAP_NONE : SC_WRAP_WORD);
    send(SCI_ALLOCATE, uptr_t(bytes.size()));
    send(SCI_APPENDTEXT, uptr_t(bytes.size() - from), sptr_t(bytes.constData() + from));
    send(SCI_SETUNDOCOLLECTION, 1);
    send(SCI_EMPTYUNDOBUFFER);
    send(SCI_SETREADONLY, readOnly);
    if (keepPlace) {
        send(SCI_SETANCHOR, uptr_t(anchor));
        send(SCI_SETCURRENTPOS, uptr_t(caret));
        send(SCI_SETFIRSTVISIBLELINE, uptr_t(line));
    } else {
        send(SCI_GOTOPOS, 0);
    }
    m_bodyStart = -1;

    const qsizetype space = bytes.startsWith("HTTP/") ? bytes.indexOf(' ') : -1;
    m_class = space > 0 && space + 1 < bytes.size() ? bytes[space + 1] : 0;
    colorStart();
    fitMargin();
}

// Of the first line, by the status of a response.
void MessageEditor::colorStart()
{
    const Tokens &t = tokens();
    QColor start = t.ink;
    switch (m_class) {
    case '2': start = t.s2; break;
    case '3': start = t.s3; break;
    case '4': start = t.s4; break;
    case '5': start = t.s5; break;
    default: break;
    }
    send(SCI_STYLESETFORE, Start, bgr(start));
}

void MessageEditor::contextMenuEvent(QContextMenuEvent *event)
{
    const bool chosen = !selection().isEmpty(), changes = !send(SCI_GETREADONLY);
    QMenu menu;
    if (changes)
        menu.addAction(tr("Cut") + u'\t' + tr("Ctrl+X"), this, [this] { send(SCI_CUT); })->setEnabled(chosen);
    menu.addAction(tr("Copy") + u'\t' + tr("Ctrl+C"), this, [this] { send(SCI_COPY); })->setEnabled(chosen);
    if (changes)
        menu.addAction(tr("Paste") + u'\t' + tr("Ctrl+V"), this, [this] { send(SCI_PASTE); });
    menu.addAction(tr("Select all") + u'\t' + tr("Ctrl+A"), this, [this] { send(SCI_SELECTALL); });
    menu.exec(event->globalPos());
}

QByteArrayView MessageEditor::view(qsizetype from, qsizetype length) const
{
    if (length <= 0)
        return {};
    return {reinterpret_cast<const char *>(send(SCI_GETRANGEPOINTER, uptr_t(from), length)), length};
}

QByteArray MessageEditor::bytes() const
{
    return view(0, send(SCI_GETLENGTH)).toByteArray();
}

void MessageEditor::setBodyOnly()
{
    m_bodyOnly = true;
}

void MessageEditor::setPlain()
{
    m_plain = true;
    send(SCI_SETEOLMODE, SC_EOL_LF);
}

QColor MessageEditor::markColor(MarkKind kind)
{
    // The same as for rows: they are made to have text on them.
    switch (kind) {
    case Changed: return highlight(2);
    case Removed: return highlight(1);
    case Added:
    case Position: return highlight(4);
    }
    return {};
}

void MessageEditor::setMarks(const QList<Mark> &marks)
{
    for (const MarkKind kind : {Changed, Removed, Added, Position}) {
        send(SCI_SETINDICATORCURRENT, uptr_t(FIRST_MARK + kind));
        send(SCI_INDICATORCLEARRANGE, 0, send(SCI_GETLENGTH));
        for (const Mark &mark : marks) {
            if (mark.kind == kind)
                send(SCI_INDICATORFILLRANGE, uptr_t(mark.from), mark.to - mark.from);
        }
    }
}

void MessageEditor::setPositionSign(const QByteArray &sign)
{
    m_sign = sign;
    markPositions();
}

void MessageEditor::markPositions()
{
    m_marking = false;
    const QByteArray text = bytes();
    QList<Mark> marks;
    for (qsizetype from = text.indexOf(m_sign); from >= 0;) {
        const qsizetype to = text.indexOf(m_sign, from + m_sign.size());
        if (to < 0)
            break;
        marks.append({from, to + m_sign.size(), Position});
        from = text.indexOf(m_sign, to + m_sign.size());
    }
    setMarks(marks);
}

void MessageEditor::choose(qsizetype from, qsizetype to)
{
    send(SCI_SETSEL, uptr_t(from), to);
    send(SCI_SCROLLRANGE, uptr_t(to), from);
}

qsizetype MessageEditor::top() const
{
    return send(SCI_POSITIONFROMPOINT, 0, 0);
}

void MessageEditor::setTop(qsizetype position)
{
    const sptr_t line = send(SCI_LINEFROMPOSITION, uptr_t(position));
    // A line can be longer than the window is wide.
    const sptr_t rows = (send(SCI_POINTYFROMPOSITION, 0, position) - send(SCI_POINTYFROMPOSITION, 0, send(SCI_POSITIONFROMLINE, uptr_t(line))))
                        / std::max<sptr_t>(1, send(SCI_TEXTHEIGHT, uptr_t(line)));
    send(SCI_SETFIRSTVISIBLELINE, uptr_t(send(SCI_VISIBLEFROMDOCLINE, uptr_t(line)) + rows));
}

void MessageEditor::setReadOnly(bool readOnly)
{
    send(SCI_SETREADONLY, readOnly);
}

bool MessageEditor::find(const QByteArray &text, bool forward)
{
    if (text.isEmpty())
        return false;
    const sptr_t length = send(SCI_GETLENGTH);
    const auto search = [&](sptr_t from, sptr_t to) {
        send(SCI_SETTARGETRANGE, uptr_t(from), to);
        return send(SCI_SEARCHINTARGET, uptr_t(text.size()), sptr_t(text.constData()));
    };
    send(SCI_SETSEARCHFLAGS, SCFIND_NONE);
    const bool chosen = send(SCI_GETSELECTIONSTART) != send(SCI_GETSELECTIONEND);
    sptr_t found = forward ? search(send(chosen ? SCI_GETSELECTIONEND : SCI_GETCURRENTPOS), length) : search(send(SCI_GETSELECTIONSTART), 0);
    if (found < 0)
        found = forward ? search(0, length) : search(length, 0);
    if (found < 0)
        return false;
    send(SCI_SETSEL, uptr_t(send(SCI_GETTARGETSTART)), send(SCI_GETTARGETEND));
    send(SCI_SCROLLCARET);
    return true;
}

qsizetype MessageEditor::selectionStart() const
{
    return send(SCI_GETSELECTIONSTART);
}

QByteArray MessageEditor::selection() const
{
    const sptr_t start = send(SCI_GETSELECTIONSTART);
    return view(start, send(SCI_GETSELECTIONEND) - start).toByteArray();
}

void MessageEditor::replaceSelection(const QByteArray &bytes)
{
    const sptr_t start = send(SCI_GETSELECTIONSTART);
    send(SCI_BEGINUNDOACTION);
    send(SCI_TARGETFROMSELECTION);
    send(SCI_REPLACETARGET, uptr_t(bytes.size()), sptr_t(bytes.constData()));
    send(SCI_ENDUNDOACTION);
    send(SCI_SETSEL, uptr_t(start), start + bytes.size());
}

void MessageEditor::undo()
{
    send(SCI_UNDO);
}

MessageEditor::Part MessageEditor::partAt(qsizetype position) const
{
    return Part(send(SCI_GETSTYLEINDEXAT, uptr_t(position)));
}

qsizetype MessageEditor::bodyStart()
{
    if (m_bodyOnly)
        return 0;
    if (m_bodyStart < 0) {
        const QByteArrayView head = view(0, std::min<qsizetype>(send(SCI_GETLENGTH), LONGEST_HEAD));
        m_bodyStart = head.size();
        for (qsizetype end = head.indexOf('\n'); end >= 0; end = head.indexOf('\n', end + 1)) {
            const QByteArrayView rest = head.sliced(end + 1);
            if (rest.startsWith('\n') || rest.startsWith("\r\n")) {
                m_bodyStart = end + (rest.startsWith('\n') ? 2 : 3);
                break;
            }
        }
    }
    return m_bodyStart;
}

// The parts of a line of JSON. Strings cannot go on in the next line, so every line stands for itself.
static void colorizeJson(QByteArrayView line, char *parts)
{
    for (qsizetype i = 0; i < line.size();) {
        const char c = line[i];
        qsizetype end = i + 1;
        if (c == '"') {
            while (end < line.size() && line[end] != '"')
                end += line[end] == '\\' ? 2 : 1;
            end = std::min(end + 1, line.size());
            qsizetype after = end;
            while (after < line.size() && line[after] == ' ')
                ++after;
            std::fill(parts + i, parts + end, char(after < line.size() && line[after] == ':' ? MessageEditor::Name : MessageEditor::String));
        } else if ((c >= '0' && c <= '9') || c == '-' || (c >= 'a' && c <= 'z')) {
            while (end < line.size() && QByteArrayView("+-.0123456789Eabcdefghijklmnopqrstuvwxyz").contains(line[end]))
                ++end;
            std::fill(parts + i, parts + end, char(MessageEditor::Number));
        }
        i = end;
    }
}

void MessageEditor::colorize(qsizetype end)
{
    const qsizetype body = bodyStart(), length = send(SCI_GETLENGTH);
    qsizetype first = body;
    while (first < length && first < body + 64 && QByteArrayView(" \t\r\n").contains(char(send(SCI_GETCHARAT, uptr_t(first)))))
        ++first;
    const char opening = first < length ? char(send(SCI_GETCHARAT, uptr_t(first))) : '\0';
    const bool json = opening == '{' || opening == '[';

    sptr_t line = send(SCI_LINEFROMPOSITION, uptr_t(send(SCI_GETENDSTYLED)));
    for (qsizetype from = send(SCI_POSITIONFROMLINE, uptr_t(line)); from < end; ++line) {
        const qsizetype next = line + 1 < send(SCI_GETLINECOUNT) ? qsizetype(send(SCI_POSITIONFROMLINE, uptr_t(line + 1))) : length;
        const qsizetype size = next - from;
        if (size <= 0)
            break;
        send(SCI_STARTSTYLING, uptr_t(from));
        if (size > LONG_LINE || m_plain) {
            send(SCI_SETSTYLING, uptr_t(size), Plain);
        } else {
            QByteArray parts(size, char(Plain));
            const QByteArrayView text = view(from, size);
            if (line == 0 && body > 0)
                parts.fill(char(Start));
            else if (from < body)
                std::fill_n(parts.data(), std::max<qsizetype>(0, text.indexOf(':')), char(Name));
            else if (json)
                colorizeJson(text, parts.data());
            send(SCI_SETSTYLINGEX, uptr_t(size), sptr_t(parts.constData()));
        }
        from = next;
    }
}

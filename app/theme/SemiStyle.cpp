#include "SemiStyle.h"

#include "Tokens.h"

#include <QAbstractButton>
#include <QAbstractScrollArea>
#include <QComboBox>
#include <QHeaderView>
#include <QLineEdit>
#include <QListWidget>
#include <QMenu>
#include <QPainter>
#include <QPainterPath>
#include <QStyleOption>
#include <QTabBar>
#include <QTreeView>

using namespace Qt::StringLiterals;

static const int SWITCH_WIDTH = 30;
static const int SWITCH_HEIGHT = 16;

static bool has(const QWidget *widget, const char *property)
{
    return widget && widget->property(property).toBool();
}

static QColor between(const QColor &a, const QColor &b, float share)
{
    return QColor::fromRgbF(a.redF() + (b.redF() - a.redF()) * share, a.greenF() + (b.greenF() - a.greenF()) * share,
                            a.blueF() + (b.blueF() - a.blueF()) * share);
}

// A box whose border lies on whole pixels.
static void box(QPainter *painter, const QRect &rect, const QColor &fill, const QColor &border, qreal width = 1)
{
    painter->save();
    painter->setRenderHint(QPainter::Antialiasing);
    painter->setBrush(fill.isValid() ? QBrush(fill) : QBrush(Qt::NoBrush));
    painter->setPen(border.isValid() ? QPen(border, width) : QPen(Qt::NoPen));
    const qreal inset = border.isValid() ? width / 2 : 0;
    painter->drawRoundedRect(QRectF(rect).adjusted(inset, inset, -inset, -inset), tokens().radius, tokens().radius);
    painter->restore();
}

static void arrow(QPainter *painter, const QPointF &center, bool down, const QColor &color)
{
    painter->save();
    painter->setRenderHint(QPainter::Antialiasing);
    painter->setPen(QPen(color, 1.5, Qt::SolidLine, Qt::RoundCap, Qt::RoundJoin));
    const qreal way = down ? 1 : -1;
    painter->drawPolyline(QPolygonF({center + QPointF(-3.5, -1.75 * way), center + QPointF(0, 1.75 * way), center + QPointF(3.5, -1.75 * way)}));
    painter->restore();
}

static void tick(QPainter *painter, const QRect &rect, const QColor &color)
{
    painter->save();
    painter->setRenderHint(QPainter::Antialiasing);
    painter->setPen(QPen(color, 1.8, Qt::SolidLine, Qt::RoundCap, Qt::RoundJoin));
    const QRectF r(rect);
    painter->drawPolyline(QPolygonF({r.topLeft() + QPointF(r.width() * 0.25, r.height() * 0.52), r.topLeft() + QPointF(r.width() * 0.43, r.height() * 0.70),
                                     r.topLeft() + QPointF(r.width() * 0.76, r.height() * 0.32)}));
    painter->restore();
}

static bool keyboardFocus(const QStyleOption *option)
{
    return (option->state & QStyle::State_HasFocus) && (option->state & QStyle::State_KeyboardFocusChange);
}

SemiStyle::SemiStyle() : QProxyStyle(u"Fusion"_s) {}

void SemiStyle::polish(QWidget *widget)
{
    QProxyStyle::polish(widget);
    if (qobject_cast<QAbstractButton *>(widget) || qobject_cast<QTabBar *>(widget) || qobject_cast<QHeaderView *>(widget)
        || qobject_cast<QComboBox *>(widget) || qobject_cast<QLineEdit *>(widget))
        widget->setAttribute(Qt::WA_Hover);
}

void SemiStyle::drawPrimitive(PrimitiveElement element, const QStyleOption *option, QPainter *painter, const QWidget *widget) const
{
    const Tokens &t = tokens();
    const bool enabled = option->state & State_Enabled;
    const bool hover = enabled && (option->state & State_MouseOver);
    switch (element) {
    case PE_PanelButtonCommand: {
        const bool down = option->state & (State_Sunken | State_On);
        QColor fill = t.raise, border = hover ? t.dim : t.line;
        if (has(widget, "primary") && enabled) {
            fill = hover ? between(t.accent, t.ink, 0.15f) : t.accent;
            border = fill;
        } else if (has(widget, "flat")) {
            fill = down || hover ? t.raise : QColor();
            border = QColor();
        }
        if (down)
            fill = between(fill.isValid() ? fill : t.raise, t.accent, 0.2f);
        if (keyboardFocus(option))
            box(painter, option->rect, fill, t.accent, 2);
        else
            box(painter, option->rect, fill, border);
        return;
    }
    case PE_PanelLineEdit:
    case PE_FrameLineEdit: {
        if (const auto *frame = qstyleoption_cast<const QStyleOptionFrame *>(option); frame && frame->lineWidth == 0)
            return;
        const bool focus = option->state & State_HasFocus;
        const QColor border = has(widget, "wrong") ? t.s5 : focus ? t.accent : hover ? t.dim : t.line;
        box(painter, option->rect, element == PE_PanelLineEdit ? t.bg : QColor(), border, focus ? 2 : 1);
        return;
    }
    case PE_IndicatorCheckBox: {
        const bool on = option->state & State_On;
        if (has(widget, "switch")) {
            const QRectF rail(option->rect);
            painter->save();
            painter->setRenderHint(QPainter::Antialiasing);
            painter->setPen(Qt::NoPen);
            painter->setBrush(on ? t.accent : hover ? between(t.line, t.dim, 0.4f) : between(t.line, t.dim, 0.2f));
            painter->drawRoundedRect(rail, rail.height() / 2, rail.height() / 2);
            const qreal size = rail.height() - 4;
            painter->setBrush(on ? t.onAccent : t.ink);
            painter->drawEllipse(QRectF(on ? rail.right() - size - 2 : rail.left() + 2, rail.top() + 2, size, size));
            painter->restore();
            return;
        }
        box(painter, option->rect, on ? t.accent : t.bg, on ? t.accent : hover ? t.ink : t.dim);
        if (on)
            tick(painter, option->rect, t.onAccent);
        return;
    }
    case PE_FrameFocusRect:
        // Buttons and fields show it themselves, and in a table the chosen row is enough.
        if (has(widget, "switch") || (widget && widget->inherits("QCheckBox")))
            box(painter, option->rect, QColor(), t.accent, 2);
        return;
    case PE_PanelItemViewRow:
        return;
    case PE_PanelItemViewItem: {
        const auto *item = qstyleoption_cast<const QStyleOptionViewItem *>(option);
        if (item && item->backgroundBrush.style() != Qt::NoBrush)
            painter->fillRect(option->rect, item->backgroundBrush);
        if (option->state & State_Selected)
            painter->fillRect(option->rect, t.sel);
        return;
    }
    case PE_PanelMenu:
        painter->fillRect(option->rect, t.raise);
        return;
    case PE_FrameMenu:
        painter->save();
        painter->setPen(t.line);
        painter->drawRect(option->rect.adjusted(0, 0, -1, -1));
        painter->restore();
        return;
    case PE_PanelTipLabel:
        painter->fillRect(option->rect, t.raise);
        painter->save();
        painter->setPen(t.line);
        painter->drawRect(option->rect.adjusted(0, 0, -1, -1));
        painter->restore();
        return;
    case PE_IndicatorArrowDown:
    case PE_IndicatorArrowUp:
    case PE_IndicatorSpinDown:
    case PE_IndicatorSpinUp:
        arrow(painter, QRectF(option->rect).center(), element == PE_IndicatorArrowDown || element == PE_IndicatorSpinDown, enabled ? t.dim : t.line);
        return;
    case PE_IndicatorTabClose: {
        const QPointF middle = QRectF(option->rect).center();
        if (hover)
            box(painter, option->rect, t.line, QColor());
        painter->save();
        painter->setRenderHint(QPainter::Antialiasing);
        painter->setPen(QPen(hover ? t.ink : t.dim, 1.4, Qt::SolidLine, Qt::RoundCap));
        painter->drawLine(middle + QPointF(-3.5, -3.5), middle + QPointF(3.5, 3.5));
        painter->drawLine(middle + QPointF(-3.5, 3.5), middle + QPointF(3.5, -3.5));
        painter->restore();
        return;
    }
    case PE_IndicatorHeaderArrow:
        return; // It is drawn together with the text, which has to make room for it.
    case PE_FrameTabBarBase:
        // Below all of it, and not only below the tabs.
        painter->fillRect(QRect(option->rect.left(), option->rect.bottom(), option->rect.width(), 1), t.line);
        return;
    case PE_FrameTabWidget:
    case PE_Frame:
    case PE_FrameStatusBarItem:
    case PE_PanelMenuBar:
        return;
    default:
        QProxyStyle::drawPrimitive(element, option, painter, widget);
    }
}

void SemiStyle::drawControl(ControlElement element, const QStyleOption *option, QPainter *painter, const QWidget *widget) const
{
    const Tokens &t = tokens();
    const bool enabled = option->state & State_Enabled;
    const bool hover = enabled && (option->state & State_MouseOver);
    switch (element) {
    case CE_PushButtonLabel:
        if (const auto *button = qstyleoption_cast<const QStyleOptionButton *>(option); button && has(widget, "primary") && enabled) {
            QStyleOptionButton own(*button);
            own.palette.setColor(QPalette::ButtonText, t.onAccent);
            QProxyStyle::drawControl(element, &own, painter, widget);
            return;
        }
        break;
    case CE_TabBarTabShape: {
        const bool on = option->state & State_Selected;
        const QRect r = option->rect;
        painter->fillRect(r, t.bg);
        painter->fillRect(QRect(r.left(), r.bottom(), r.width(), 1), t.line);
        if (on)
            painter->fillRect(QRect(r.left() + 4, r.bottom() - 1, r.width() - 8, 2), t.accent);
        if (keyboardFocus(option))
            box(painter, r.adjusted(3, 4, -3, -5), QColor(), t.accent, 2);
        return;
    }
    case CE_TabBarTabLabel: {
        const auto *tab = qstyleoption_cast<const QStyleOptionTab *>(option);
        if (!tab)
            break;
        const bool on = option->state & State_Selected;
        painter->save();
        painter->setPen(!enabled ? t.line : on || hover ? t.ink : t.dim);
        // Beside the button that closes it, if there is one.
        const QRect room = option->rect.adjusted(0, 0, tab->rightButtonSize.width() > 0 ? -tab->rightButtonSize.width() - 4 : 0, 0);
        painter->drawText(room, Qt::AlignCenter | Qt::TextShowMnemonic, tab->text);
        painter->restore();
        return;
    }
    case CE_Header:
        // The usual way makes room for the arrow in a place where it is not.
        if (const auto *header = qstyleoption_cast<const QStyleOptionHeader *>(option)) {
            QStyleOptionHeader part(*header);
            drawControl(CE_HeaderSection, &part, painter, widget);
            part.rect = option->rect.adjusted(9, 0, -9, 0);
            drawControl(CE_HeaderLabel, &part, painter, widget);
            return;
        }
        break;
    case CE_HeaderSection: {
        const QRect r = option->rect;
        painter->fillRect(r, hover ? between(t.raise, t.line, 0.6f) : t.raise);
        painter->fillRect(QRect(r.left(), r.bottom(), r.width(), 1), t.line);
        painter->fillRect(QRect(r.right(), r.top() + 6, 1, r.height() - 12), t.line);
        return;
    }
    case CE_HeaderEmptyArea:
        painter->fillRect(option->rect, t.raise);
        painter->fillRect(QRect(option->rect.left(), option->rect.bottom(), option->rect.width(), 1), t.line);
        return;
    case CE_HeaderLabel:
        if (const auto *header = qstyleoption_cast<const QStyleOptionHeader *>(option)) {
            painter->save();
            painter->setPen(header->sortIndicator == QStyleOptionHeader::None ? t.dim : t.ink);
            QRect r = option->rect;
            if (header->sortIndicator != QStyleOptionHeader::None) {
                arrow(painter, QPointF(r.right() - 4, r.center().y() + 0.5), header->sortIndicator == QStyleOptionHeader::SortUp, t.accent);
                r.adjust(0, 0, -14, 0);
            }
            painter->drawText(r, int(header->textAlignment) | Qt::TextSingleLine,
                              option->fontMetrics.elidedText(header->text, Qt::ElideRight, r.width()));
            painter->restore();
            return;
        }
        break;
    case CE_Splitter:
        painter->fillRect(option->rect, hover ? t.accent : t.line);
        return;
    case CE_MenuBarEmptyArea:
        painter->fillRect(option->rect, t.bg);
        return;
    case CE_MenuBarItem:
        if (const auto *item = qstyleoption_cast<const QStyleOptionMenuItem *>(option)) {
            painter->fillRect(option->rect, t.bg);
            if (option->state & (State_Selected | State_Sunken))
                box(painter, option->rect.adjusted(1, 2, -1, -2), t.raise, QColor());
            painter->save();
            painter->setPen(enabled ? t.ink : t.dim);
            const bool underline = proxy()->styleHint(SH_UnderlineShortcut, option, widget, nullptr);
            painter->drawText(option->rect, Qt::AlignCenter | (underline ? Qt::TextShowMnemonic : Qt::TextHideMnemonic), item->text);
            painter->restore();
            return;
        }
        break;
    case CE_MenuItem:
        if (const auto *item = qstyleoption_cast<const QStyleOptionMenuItem *>(option)) {
            const QRect r = option->rect;
            if (item->menuItemType == QStyleOptionMenuItem::Separator) {
                painter->fillRect(QRect(r.left(), r.center().y(), r.width(), 1), t.line);
                return;
            }
            if (enabled && (option->state & State_Selected))
                box(painter, r.adjusted(4, 0, -4, 0), t.sel, QColor());
            if (item->checkType != QStyleOptionMenuItem::NotCheckable && item->checked)
                tick(painter, QRect(r.left() + 9, r.center().y() - 7, 15, 15), t.accent);
            if (!item->icon.isNull())
                item->icon.paint(painter, QRect(r.left() + 9, r.center().y() - 7, 15, 15));
            const qsizetype cut = item->text.indexOf(u'\t');
            const QRect text = r.adjusted(32, 0, -16, 0);
            painter->save();
            painter->setFont(item->font);
            painter->setPen(enabled ? t.ink : option->palette.color(QPalette::Disabled, QPalette::Text));
            const bool underline = proxy()->styleHint(SH_UnderlineShortcut, option, widget, nullptr);
            const int flags = Qt::AlignVCenter | Qt::TextSingleLine | (underline ? Qt::TextShowMnemonic : Qt::TextHideMnemonic);
            painter->drawText(text, flags | Qt::AlignLeft, item->text.left(cut));
            if (cut >= 0) {
                if (enabled)
                    painter->setPen(t.dim);
                painter->drawText(text, flags | Qt::AlignRight, item->text.mid(cut + 1));
            }
            painter->restore();
            if (item->menuItemType == QStyleOptionMenuItem::SubMenu) {
                painter->save();
                painter->translate(r.right() - 14, r.center().y() + 0.5);
                painter->rotate(-90);
                arrow(painter, QPointF(0, 0), true, enabled ? t.dim : t.line);
                painter->restore();
            }
            return;
        }
        break;
    default:
        break;
    }
    QProxyStyle::drawControl(element, option, painter, widget);
}

void SemiStyle::drawComplexControl(ComplexControl control, const QStyleOptionComplex *option, QPainter *painter, const QWidget *widget) const
{
    const Tokens &t = tokens();
    const bool enabled = option->state & State_Enabled;
    const bool hover = enabled && (option->state & State_MouseOver);
    if (control == CC_ScrollBar) {
        painter->fillRect(option->rect, t.panel);
        const auto *bar = qstyleoption_cast<const QStyleOptionSlider *>(option);
        if (!bar || bar->maximum <= bar->minimum)
            return;
        const QRect handle = subControlRect(control, option, SC_ScrollBarSlider, widget).adjusted(3, 3, -3, -3);
        const bool held = (option->activeSubControls & SC_ScrollBarSlider) && (option->state & (State_Sunken | State_MouseOver));
        painter->save();
        painter->setRenderHint(QPainter::Antialiasing);
        painter->setPen(Qt::NoPen);
        painter->setBrush(between(t.line, t.dim, held ? 0.8f : 0.35f));
        painter->drawRoundedRect(handle, 3, 3);
        painter->restore();
        return;
    }
    if (control == CC_ComboBox) {
        const auto *combo = qstyleoption_cast<const QStyleOptionComboBox *>(option);
        const bool focus = option->state & State_HasFocus;
        box(painter, option->rect, combo && combo->editable ? t.bg : t.raise, focus ? t.accent : hover ? t.dim : t.line, focus ? 2 : 1);
        arrow(painter, QRectF(subControlRect(control, option, SC_ComboBoxArrow, widget)).center(), true, enabled ? t.dim : t.line);
        return;
    }
    if (control == CC_SpinBox) {
        const auto *spin = qstyleoption_cast<const QStyleOptionSpinBox *>(option);
        const bool focus = option->state & State_HasFocus;
        box(painter, option->rect, t.bg, focus ? t.accent : hover ? t.dim : t.line, focus ? 2 : 1);
        if (spin) {
            arrow(painter, QRectF(subControlRect(control, option, SC_SpinBoxUp, widget)).center(), false,
                  spin->stepEnabled & QAbstractSpinBox::StepUpEnabled ? t.dim : t.line);
            arrow(painter, QRectF(subControlRect(control, option, SC_SpinBoxDown, widget)).center(), true,
                  spin->stepEnabled & QAbstractSpinBox::StepDownEnabled ? t.dim : t.line);
        }
        return;
    }
    QProxyStyle::drawComplexControl(control, option, painter, widget);
}

int SemiStyle::pixelMetric(PixelMetric metric, const QStyleOption *option, const QWidget *widget) const
{
    switch (metric) {
    case PM_SplitterWidth:
        return 1; // Qt itself makes such a thin one easier to grab.
    case PM_ScrollBarExtent:
        return 12;
    case PM_ScrollBarSliderMin:
        return 32;
    case PM_ScrollView_ScrollBarSpacing:
    case PM_TabBarBaseHeight:
    case PM_TabBarBaseOverlap:
    case PM_TabBarTabShiftVertical:
    case PM_TabBarTabShiftHorizontal:
    case PM_ButtonShiftHorizontal:
    case PM_ButtonShiftVertical:
    case PM_MenuBarPanelWidth:
        return 0;
    case PM_DefaultFrameWidth:
        return qobject_cast<const QAbstractScrollArea *>(widget) ? 0 : 1;
    case PM_IndicatorWidth:
        return has(widget, "switch") ? SWITCH_WIDTH : 16;
    case PM_IndicatorHeight:
        return SWITCH_HEIGHT;
    case PM_CheckBoxLabelSpacing:
        return tokens().gap;
    case PM_HeaderMargin:
        return 8;
    case PM_FocusFrameHMargin:
        return qobject_cast<const QTreeView *>(widget) ? 3 : 8; // The distance of text from the edge of its cell.
    case PM_MenuPanelWidth:
        return 1;
    case PM_MenuVMargin:
        return 4;
    case PM_MenuHMargin:
        return 0;
    case PM_MenuBarHMargin:
        return 6;
    case PM_MenuBarItemSpacing:
        return 2;
    default:
        return QProxyStyle::pixelMetric(metric, option, widget);
    }
}

int SemiStyle::styleHint(StyleHint hint, const QStyleOption *option, const QWidget *widget, QStyleHintReturn *data) const
{
    switch (hint) {
    case SH_TabBar_Alignment:
        return Qt::AlignLeft;
    case SH_ItemView_ShowDecorationSelected:
        return true;
    case SH_UnderlineShortcut:
    case SH_EtchDisabledText:
    case SH_DitherDisabledText:
    case SH_ComboBox_Popup:
        return 0;
    case SH_ScrollBar_LeftClickAbsolutePosition:
        return 1;
    default:
        return QProxyStyle::styleHint(hint, option, widget, data);
    }
}

QSize SemiStyle::sizeFromContents(ContentsType type, const QStyleOption *option, const QSize &size, const QWidget *widget) const
{
    const Tokens &t = tokens();
    switch (type) {
    case CT_PushButton:
        return {std::max(size.width() + 24, t.controlHeight), t.controlHeight};
    case CT_LineEdit:
        return {size.width() + 12, t.controlHeight};
    case CT_ComboBox:
    case CT_SpinBox:
        return {size.width() + 36, t.controlHeight};
    case CT_TabBarTab:
        return {size.width() + 6, 34};
    case CT_HeaderSection:
        return {QProxyStyle::sizeFromContents(type, option, size, widget).width(), t.controlHeight};
    case CT_ItemViewItem: {
        const QSize usual = QProxyStyle::sizeFromContents(type, option, size, widget);
        const bool roomy = qobject_cast<const QTreeView *>(widget) || qobject_cast<const QListWidget *>(widget);
        return roomy ? QSize(usual.width(), std::max(usual.height(), 23)) : usual;
    }
    case CT_MenuBarItem:
        return {size.width() + 18, t.controlHeight};
    case CT_MenuItem:
        if (const auto *item = qstyleoption_cast<const QStyleOptionMenuItem *>(option)) {
            if (item->menuItemType == QStyleOptionMenuItem::Separator)
                return {size.width(), 9};
            const int shortcut = item->text.contains(u'\t') ? item->reservedShortcutWidth + 32 : 0;
            return {size.width() + 32 + 24 + shortcut, t.controlHeight};
        }
        break;
    default:
        break;
    }
    return QProxyStyle::sizeFromContents(type, option, size, widget);
}

QRect SemiStyle::subControlRect(ComplexControl control, const QStyleOptionComplex *option, SubControl part, const QWidget *widget) const
{
    const QRect r = option->rect;
    if (control == CC_ScrollBar) {
        const auto *bar = qstyleoption_cast<const QStyleOptionSlider *>(option);
        if (!bar)
            return {};
        // No buttons at the ends: the whole length belongs to the handle.
        const bool flat = bar->orientation == Qt::Horizontal;
        const int length = flat ? r.width() : r.height();
        const qint64 range = qint64(bar->maximum) - bar->minimum;
        int handle = length;
        if (range > 0)
            handle = int(std::clamp<qint64>(qint64(bar->pageStep) * length / (range + bar->pageStep), std::min(32, length), length));
        const int start = sliderPositionFromValue(bar->minimum, bar->maximum, bar->sliderPosition, length - handle, bar->upsideDown);
        const auto along = [&](int from, int size) { return flat ? QRect(r.left() + from, r.top(), size, r.height()) : QRect(r.left(), r.top() + from, r.width(), size); };
        switch (part) {
        case SC_ScrollBarSlider:
            return along(start, handle);
        case SC_ScrollBarSubPage:
            return along(0, start);
        case SC_ScrollBarAddPage:
            return along(start + handle, length - start - handle);
        case SC_ScrollBarGroove:
            return r;
        default:
            return {};
        }
    }
    if (control == CC_ComboBox) {
        if (part == SC_ComboBoxArrow)
            return visualRect(option->direction, r, QRect(r.right() - 24, r.top(), 20, r.height()));
        if (part == SC_ComboBoxEditField)
            return visualRect(option->direction, r, r.adjusted(8, 1, -26, -1));
    }
    if (control == CC_SpinBox) {
        const int half = r.height() / 2;
        if (part == SC_SpinBoxUp)
            return QRect(r.right() - 20, r.top() + 2, 18, half - 2);
        if (part == SC_SpinBoxDown)
            return QRect(r.right() - 20, r.top() + half, 18, half - 2);
        if (part == SC_SpinBoxEditField)
            return r.adjusted(6, 1, -22, -1);
    }
    return QProxyStyle::subControlRect(control, option, part, widget);
}

QRect SemiStyle::subElementRect(SubElement element, const QStyleOption *option, const QWidget *widget) const
{
    if (element == SE_LineEditContents) {
        const auto *frame = qstyleoption_cast<const QStyleOptionFrame *>(option);
        return frame && frame->lineWidth == 0 ? option->rect : option->rect.adjusted(6, 1, -6, -1);
    }
    // In line with the tabs, whatever its own height.
    if (element == SE_TabWidgetRightCorner) {
        if (const auto *frame = qstyleoption_cast<const QStyleOptionTabWidgetFrame *>(option)) {
            const int width = frame->rightCornerWidgetSize.width();
            return {option->rect.right() - width + 1, option->rect.top(), width, frame->tabBarSize.height()};
        }
    }
    return QProxyStyle::subElementRect(element, option, widget);
}

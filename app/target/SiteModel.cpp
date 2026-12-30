#include "SiteModel.h"

#include "CoreClient.h"
#include "Tokens.h"

#include <QIcon>
#include <QPainter>
#include <QPainterPath>

#include <algorithm>
#include <array>

using namespace Qt::StringLiterals;

enum class Shape { SafeHost, Host, Folder, File };

static QPixmap draw(Shape shape, const QColor &color)
{
    // Large enough for any screen.
    QPixmap pixmap(64, 64);
    pixmap.fill(Qt::transparent);
    QPainter p(&pixmap);
    p.setRenderHint(QPainter::Antialiasing);
    p.scale(4, 4);
    p.setPen(QPen(color, 1.3, Qt::SolidLine, Qt::RoundCap, Qt::RoundJoin));
    QPainterPath path;
    switch (shape) {
    case Shape::SafeHost:
        path.moveTo(5.2, 7.2);
        path.lineTo(5.2, 5.2);
        path.cubicTo(5.2, 1.4, 10.8, 1.4, 10.8, 5.2);
        path.lineTo(10.8, 7.2);
        path.addRoundedRect(QRectF(3.4, 7.2, 9.2, 6.4), 1.2, 1.2);
        break;
    case Shape::Host:
        path.addEllipse(QRectF(2.4, 2.4, 11.2, 11.2));
        path.addEllipse(QRectF(5.4, 2.4, 5.2, 11.2));
        path.moveTo(2.6, 8);
        path.lineTo(13.4, 8);
        break;
    case Shape::Folder:
        path.moveTo(2.4, 12.6);
        path.lineTo(2.4, 3.6);
        path.lineTo(6.4, 3.6);
        path.lineTo(7.8, 5.4);
        path.lineTo(13.6, 5.4);
        path.lineTo(13.6, 12.6);
        path.closeSubpath();
        break;
    case Shape::File:
        path.moveTo(9.4, 2.4);
        path.lineTo(4, 2.4);
        path.lineTo(4, 13.6);
        path.lineTo(12, 13.6);
        path.lineTo(12, 5);
        path.closeSubpath();
        path.moveTo(9.4, 2.4);
        path.lineTo(9.4, 5);
        path.lineTo(12, 5);
        break;
    }
    p.drawPath(path);
    return pixmap;
}

static QIcon icon(Shape shape)
{
    static Theme theme = currentTheme();
    static std::array<QIcon, 4> icons;
    if (theme != currentTheme()) {
        theme = currentTheme();
        icons = {};
    }
    QIcon &icon = icons[size_t(shape)];
    if (icon.isNull())
        icon = draw(shape, shape == Shape::SafeHost ? tokens().s2 : tokens().dim);
    return icon;
}

SiteModel::SiteModel(CoreClient *core, QObject *parent) : QAbstractItemModel(parent), m_core(core), m_top(std::make_unique<Node>())
{
    m_top->item.hasChildren = true;
    refresh();
    connect(themeNotifier(), &ThemeNotifier::changed, this, [this] { emit layoutChanged(); });
}

SiteModel::~SiteModel() = default;

SiteModel::Node *SiteModel::node(const QModelIndex &index) const
{
    return index.isValid() ? static_cast<Node *>(index.internalPointer()) : m_top.get();
}

QModelIndex SiteModel::indexOf(Node *node) const
{
    return node == m_top.get() ? QModelIndex() : createIndex(node->row, 0, node);
}

QModelIndex SiteModel::index(int row, int column, const QModelIndex &parent) const
{
    const Node *above = node(parent);
    return column == 0 && row >= 0 && row < int(above->children.size()) ? createIndex(row, 0, above->children[size_t(row)].get()) : QModelIndex();
}

QModelIndex SiteModel::parent(const QModelIndex &child) const
{
    return child.isValid() ? indexOf(node(child)->parent) : QModelIndex();
}

int SiteModel::rowCount(const QModelIndex &parent) const
{
    return int(node(parent)->children.size());
}

int SiteModel::columnCount(const QModelIndex &) const
{
    return 1;
}

bool SiteModel::hasChildren(const QModelIndex &parent) const
{
    return node(parent)->item.hasChildren;
}

bool SiteModel::canFetchMore(const QModelIndex &parent) const
{
    const Node *place = node(parent);
    return !place->loaded && place->item.hasChildren;
}

void SiteModel::fetchMore(const QModelIndex &parent)
{
    refresh(node(parent));
}

QVariant SiteModel::data(const QModelIndex &index, int role) const
{
    if (!index.isValid())
        return {};
    const Node *place = node(index);
    switch (role) {
    case Qt::DisplayRole:
        return place->item.name.isEmpty() ? u"/"_s : place->item.name.left(500);
    case Qt::DecorationRole:
        if (place->parent == m_top.get())
            return icon(place->item.name.startsWith(u"https:"_s) ? Shape::SafeHost : Shape::Host);
        return icon(place->item.hasChildren ? Shape::Folder : Shape::File);
    case Qt::ForegroundRole:
        // Nobody has asked for it itself.
        return place->item.requested || place->parent == m_top.get() ? tokens().ink : tokens().dim;
    default:
        return {};
    }
}

QString SiteModel::url(const QModelIndex &index) const
{
    return index.isValid() ? node(index)->item.url : QString();
}

QStringList SiteModel::names(const Node *node) const
{
    QStringList names;
    for (; node->parent; node = node->parent)
        names.prepend(node->item.name);
    return names;
}

QStringList SiteModel::names(const QModelIndex &index) const
{
    return names(node(index));
}

QModelIndex SiteModel::find(const QStringList &names)
{
    Node *place = m_top.get();
    for (const QString &name : names) {
        if (!place->loaded)
            refresh(place);
        const auto found = std::ranges::find_if(place->children, [&](const auto &child) { return child->item.name == name; });
        if (found == place->children.end())
            return {};
        place = found->get();
    }
    return indexOf(place);
}

void SiteModel::setInScopeOnly(bool on)
{
    m_inScope = on;
}

void SiteModel::reset()
{
    beginResetModel();
    m_top->children.clear();
    m_top->loaded = false;
    endResetModel();
    refresh();
}

void SiteModel::refresh()
{
    refresh(m_top.get());
}

// Nothing ever goes away without a reset, and the core has everything in the same order.
void SiteModel::refresh(Node *place)
{
    const QList<SiteItem> now = m_core->siteChildren(names(place), m_inScope);
    place->loaded = true;
    const size_t before = place->children.size();
    for (qsizetype at = 0; at < now.size();) {
        if (at < qsizetype(place->children.size()) && place->children[size_t(at)]->item.name == now[at].name) {
            Node *child = place->children[size_t(at)].get();
            const bool first = now[at].hasChildren && !child->item.hasChildren;
            if (first || child->item.requested != now[at].requested) {
                child->item = now[at];
                emit dataChanged(indexOf(child), indexOf(child));
            }
            // The view only sees that something is there now when it comes.
            if (child->loaded || first)
                refresh(child);
            ++at;
            continue;
        }
        // All new ones up to the next that is there.
        const QString next = at < qsizetype(place->children.size()) ? place->children[size_t(at)]->item.name : QString();
        const bool last = at >= qsizetype(place->children.size());
        qsizetype end = at;
        while (end < now.size() && (last || now[end].name != next))
            ++end;
        beginInsertRows(indexOf(place), int(at), int(end - 1));
        std::vector<std::unique_ptr<Node>> fresh;
        for (qsizetype i = at; i < end; ++i) {
            fresh.push_back(std::make_unique<Node>());
            fresh.back()->item = now[i];
            fresh.back()->parent = place;
        }
        place->children.insert(place->children.begin() + at, std::make_move_iterator(fresh.begin()), std::make_move_iterator(fresh.end()));
        for (size_t i = size_t(at); i < place->children.size(); ++i)
            place->children[i]->row = int(i);
        endInsertRows();
        at = end;
    }
    Q_ASSERT(place->children.size() >= before);
}

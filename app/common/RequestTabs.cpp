#include "RequestTabs.h"

#include "Tokens.h"

#include <QApplication>
#include <QInputDialog>
#include <QLabel>
#include <QMenu>
#include <QMessageBox>
#include <QPointer>
#include <QPushButton>
#include <QStackedWidget>
#include <QTabBar>
#include <QTabWidget>
#include <QVBoxLayout>

using namespace Qt::StringLiterals;

static QString shown(QString name)
{
    return name.replace(u'&', u"&&"_s);
}

RequestTabs::RequestTabs(const QString &emptyText, const QString &addText, QWidget *parent)
    : QWidget(parent), m_stack(new QStackedWidget), m_tabs(new QTabWidget)
{
    auto *empty = new QWidget;
    auto *middle = new QVBoxLayout(empty);
    auto *text = new QLabel(emptyText);
    text->setAlignment(Qt::AlignCenter);
    text->setForegroundRole(QPalette::PlaceholderText);
    auto *begin = new QPushButton(addText);
    begin->setProperty("primary", true);
    middle->addStretch();
    middle->addWidget(text);
    middle->addSpacing(tokens().gap);
    middle->addWidget(begin, 0, Qt::AlignHCenter);
    middle->addStretch();

    m_tabs->setDocumentMode(true);
    m_tabs->setTabsClosable(true);
    auto *add = new QPushButton(addText);
    add->setProperty("flat", true);
    m_tabs->setCornerWidget(add);
    m_stack->addWidget(empty);
    m_stack->addWidget(m_tabs);
    auto *all = new QVBoxLayout(this);
    all->setContentsMargins(0, 0, 0, 0);
    all->addWidget(m_stack);

    connect(begin, &QPushButton::clicked, this, [this] { addEmpty(); });
    connect(add, &QPushButton::clicked, this, [this] { addEmpty(); });
    connect(m_tabs, &QTabWidget::tabCloseRequested, this, &RequestTabs::close);
    connect(m_tabs->tabBar(), &QTabBar::tabBarDoubleClicked, this, &RequestTabs::askForName);
    m_tabs->tabBar()->setContextMenuPolicy(Qt::CustomContextMenu);
    connect(m_tabs->tabBar(), &QWidget::customContextMenuRequested, this, [this](const QPoint &place) {
        const int index = m_tabs->tabBar()->tabAt(place);
        if (index < 0)
            return;
        QMenu menu;
        menu.addAction(tr("Rename…"), this, [this, index] { askForName(index); });
        menu.addAction(tr("Close"), this, [this, index] { close(index); });
        menu.exec(m_tabs->tabBar()->mapToGlobal(place));
    });
}

QStringList RequestTabs::names() const
{
    QStringList names;
    for (int i = 0; i < m_tabs->count(); ++i)
        names << m_tabs->tabText(i).replace(u"&&"_s, u"&"_s);
    return names;
}

int RequestTabs::count() const
{
    return m_tabs->count();
}

QWidget *RequestTabs::page(int index) const
{
    return m_tabs->widget(index);
}

void RequestTabs::addPage(QWidget *page, const QString &name)
{
    m_tabs->addTab(page, shown(name));
    showPages();
}

void RequestTabs::showLast()
{
    m_tabs->setCurrentIndex(m_tabs->count() - 1);
}

void RequestTabs::removeAll()
{
    while (m_tabs->count() > 0)
        delete m_tabs->widget(0);
    showPages();
}

void RequestTabs::rename(int index, const QString &name)
{
    if (name.trimmed().isEmpty() || index < 0 || index >= m_tabs->count())
        return;
    m_tabs->setTabText(index, shown(name.trimmed()));
    nameChanged(m_tabs->widget(index), name.trimmed());
}

void RequestTabs::askForName(int index)
{
    if (index < 0)
        return;
    const QPointer<QWidget> page = m_tabs->widget(index);
    bool fine = false;
    const QString name = QInputDialog::getText(this, tr("Rename"), tr("Name of this tab"), QLineEdit::Normal, names().value(index), &fine);
    // Others may have come and gone meanwhile.
    if (fine && page)
        rename(m_tabs->indexOf(page), name);
}

void RequestTabs::close(int index)
{
    const QPointer<QWidget> page = m_tabs->widget(index);
    if (!page)
        return;
    if (const QString loss = whatIsLost(page); !loss.isEmpty()) {
        QMessageBox box(QMessageBox::Question, QApplication::applicationName(), tr("Close this tab?"), QMessageBox::Cancel, this);
        box.setInformativeText(loss);
        QPushButton *close = box.addButton(tr("Close"), QMessageBox::AcceptRole);
        box.exec();
        if (box.clickedButton() != close || !page)
            return;
    }
    closed(page);
    delete page;
    showPages();
}

void RequestTabs::showPages()
{
    m_stack->setCurrentIndex(m_tabs->count() > 0 ? 1 : 0);
}

#include "ComparerPage.h"

#include "CompareWindow.h"
#include "Tokens.h"

#include <QClipboard>
#include <QFile>
#include <QFileDialog>
#include <QFocusEvent>
#include <QGuiApplication>
#include <QHBoxLayout>
#include <QHeaderView>
#include <QLabel>
#include <QLocale>
#include <QPushButton>
#include <QTableWidget>
#include <QVBoxLayout>

#include <utility>

using namespace Qt::StringLiterals;

// More than this is not compared in a sensible time, and hardly looked at.
static const qint64 LARGEST = 64 << 20;

static QTableWidget *makeTable()
{
    const Tokens &t = tokens();
    auto *table = new QTableWidget;
    table->setColumnCount(3);
    table->setHorizontalHeaderLabels({ComparerPage::tr("#"), ComparerPage::tr("Length"), ComparerPage::tr("Data")});
    table->setSelectionBehavior(QTableWidget::SelectRows);
    table->setSelectionMode(QTableWidget::SingleSelection);
    table->setEditTriggers(QTableWidget::NoEditTriggers);
    table->setShowGrid(false);
    table->setWordWrap(false);
    table->verticalHeader()->hide();
    table->verticalHeader()->setSectionResizeMode(QHeaderView::Fixed);
    table->verticalHeader()->setDefaultSectionSize(t.rowHeight);
    table->horizontalHeader()->setHighlightSections(false);
    table->horizontalHeader()->setDefaultAlignment(Qt::AlignLeft | Qt::AlignVCenter);
    table->horizontalHeader()->setStretchLastSection(true);
    table->setColumnWidth(0, 50);
    table->setColumnWidth(1, 90);
    return table;
}

ComparerPage::ComparerPage(CoreClient *core, QWidget *parent)
    : QWidget(parent), m_core(core), m_first(makeTable()), m_second(makeTable()), m_used(m_first), m_remove(new QPushButton(tr("Remove"))),
      m_clear(new QPushButton(tr("Clear"))), m_words(new QPushButton(tr("Words"))), m_bytes(new QPushButton(tr("Bytes"))), m_problem(new QLabel)
{
    const Tokens &t = tokens();
    auto *text = new QLabel(tr("Shows what is different between two messages. Send them here from the menu of any message, or paste or load them."));
    text->setWordWrap(true);
    text->setForegroundRole(QPalette::PlaceholderText);

    auto *buttons = new QHBoxLayout;
    buttons->setSpacing(t.gap);
    auto *paste = new QPushButton(tr("Paste")), *load = new QPushButton(tr("Load…"));
    paste->setObjectName(u"paste"_s);
    m_remove->setObjectName(u"remove"_s);
    m_words->setObjectName(u"words"_s);
    m_bytes->setObjectName(u"bytes"_s);
    m_words->setProperty("primary", true);
    m_words->setToolTip(tr("Best for text such as HTML and JSON"));
    m_bytes->setToolTip(tr("Best for small differences, such as in a token"));
    for (QPushButton *button : {paste, load, m_remove, m_clear})
        buttons->addWidget(button);
    buttons->addWidget(m_problem, 1);
    m_problem->setTextFormat(Qt::PlainText);
    buttons->addWidget(new QLabel(tr("Compare:")));
    buttons->addWidget(m_words);
    buttons->addWidget(m_bytes);

    auto *lists = new QHBoxLayout;
    lists->setSpacing(16);
    for (const auto &[table, name] : {std::pair(m_first, tr("Select item 1:")), std::pair(m_second, tr("Select item 2:"))}) {
        auto *column = new QVBoxLayout;
        column->setSpacing(6);
        column->addWidget(new QLabel(name));
        column->addWidget(table, 1);
        lists->addLayout(column, 1);
        connect(table, &QTableWidget::itemSelectionChanged, this, [this, table] {
            m_used = table;
            updateButtons();
        });
        connect(table, &QTableWidget::cellPressed, this, [this, table] { m_used = table; });
    }
    m_first->setObjectName(u"first"_s);
    m_second->setObjectName(u"second"_s);

    auto *all = new QVBoxLayout(this);
    all->setContentsMargins(16, 14, 16, 14);
    all->setSpacing(12);
    all->addWidget(text);
    all->addLayout(buttons);
    all->addLayout(lists, 1);

    connect(paste, &QPushButton::clicked, this, [this] {
        if (const QByteArray bytes = QGuiApplication::clipboard()->text().toUtf8(); !bytes.isEmpty())
            add(bytes);
    });
    connect(load, &QPushButton::clicked, this, &ComparerPage::load);
    connect(m_remove, &QPushButton::clicked, this, &ComparerPage::remove);
    connect(m_clear, &QPushButton::clicked, this, [this] {
        m_items.clear();
        show();
    });
    connect(m_words, &QPushButton::clicked, this, [this] { compare(true); });
    connect(m_bytes, &QPushButton::clicked, this, [this] { compare(false); });
    updateButtons();
}

ComparerPage::~ComparerPage()
{
    closeWindows();
}

void ComparerPage::closeWindows()
{
    for (const QPointer<CompareWindow> &window : std::exchange(m_windows, {}))
        delete window;
}

void ComparerPage::load()
{
    const QString path = QFileDialog::getOpenFileName(this, tr("Load a file to compare"));
    if (path.isEmpty())
        return;
    QFile file(path);
    if (!file.open(QFile::ReadOnly))
        m_problem->setText(tr("%1 cannot be read: %2").arg(path, file.errorString()));
    else if (file.size() > LARGEST)
        m_problem->setText(tr("%1 is larger than %2 MB").arg(path).arg(LARGEST >> 20));
    else
        add(file.readAll());
}

// The two that came last are what one wants to compare.
void ComparerPage::add(const QByteArray &bytes)
{
    m_problem->clear();
    m_items.append({m_next++, bytes});
    show();
    const int last = int(m_items.size()) - 1;
    m_first->selectRow(std::max(0, last - 1));
    m_second->selectRow(last);
}

void ComparerPage::remove()
{
    const int row = m_used->currentRow();
    if (row < 0 || row >= m_items.size())
        return;
    m_items.removeAt(row);
    show();
}

void ComparerPage::show()
{
    for (QTableWidget *table : {m_first, m_second}) {
        const QSignalBlocker quiet(table);
        table->setRowCount(int(m_items.size()));
        for (int row = 0; row < m_items.size(); ++row) {
            const Item &item = m_items[row];
            auto *text = new QTableWidgetItem(QString::fromUtf8(item.bytes.left(400)).simplified());
            text->setFont(tokens().mono);
            table->setItem(row, 0, new QTableWidgetItem(QString::number(item.number)));
            table->setItem(row, 1, new QTableWidgetItem(QLocale().toString(item.bytes.size())));
            table->setItem(row, 2, text);
        }
    }
    updateButtons();
}

void ComparerPage::updateButtons()
{
    const auto chosen = [this](const QTableWidget *table) { return table->currentRow() >= 0 && table->currentRow() < m_items.size(); };
    m_remove->setEnabled(chosen(m_used));
    m_clear->setEnabled(!m_items.isEmpty());
    m_words->setEnabled(chosen(m_first) && chosen(m_second));
    m_bytes->setEnabled(m_words->isEnabled());
}

CompareWindow *ComparerPage::compare(bool words)
{
    const Item &first = m_items[m_first->currentRow()], &second = m_items[m_second->currentRow()];
    auto *window = new CompareWindow(m_core, {tr("Item %1").arg(first.number), first.bytes}, {tr("Item %1").arg(second.number), second.bytes},
                                     words, nullptr);
    m_windows.removeAll(nullptr);
    m_windows << window;
    window->show();
    return window;
}

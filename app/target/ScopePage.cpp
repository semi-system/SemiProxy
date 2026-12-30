#include "ScopePage.h"

#include "CoreClient.h"
#include "Tokens.h"

#include <QCheckBox>
#include <QComboBox>
#include <QDialog>
#include <QDialogButtonBox>
#include <QFormLayout>
#include <QHBoxLayout>
#include <QHeaderView>
#include <QLabel>
#include <QLineEdit>
#include <QPushButton>
#include <QScopedValueRollback>
#include <QTableWidget>
#include <QVBoxLayout>

using namespace Qt::StringLiterals;

ScopePage::ScopePage(CoreClient *core, QWidget *parent)
    : QWidget(parent), m_core(core), m_table(new QTableWidget), m_edit(new QPushButton(tr("Edit…"))), m_remove(new QPushButton(tr("Remove"))),
      m_problem(new QLabel)
{
    const Tokens &t = tokens();
    auto *text = new QLabel(tr("What you are working on. The history and Intercept can leave out everything else. A rule is the start of an "
                               "address, such as https://example.com/api; without https:// it means both kinds, and *.example.com means every "
                               "host below it. Without a rule that includes something, everything is in scope that is not excluded."));
    text->setWordWrap(true);
    text->setForegroundRole(QPalette::PlaceholderText);
    text->setMaximumWidth(900);

    m_table->setColumnCount(3);
    m_table->setHorizontalHeaderLabels({tr("Rule"), tr("Address"), tr("Kind")});
    m_table->setSelectionBehavior(QTableWidget::SelectRows);
    m_table->setSelectionMode(QTableWidget::SingleSelection);
    m_table->setEditTriggers(QTableWidget::NoEditTriggers);
    m_table->setShowGrid(false);
    m_table->verticalHeader()->hide();
    m_table->verticalHeader()->setSectionResizeMode(QHeaderView::Fixed);
    m_table->verticalHeader()->setMinimumSectionSize(t.controlHeight);
    m_table->verticalHeader()->setDefaultSectionSize(t.controlHeight);
    m_table->horizontalHeader()->setHighlightSections(false);
    m_table->horizontalHeader()->setDefaultAlignment(Qt::AlignLeft | Qt::AlignVCenter);
    m_table->setColumnWidth(0, 130);
    m_table->horizontalHeader()->setSectionResizeMode(1, QHeaderView::Stretch);
    m_table->setColumnWidth(2, 160);

    auto *add = new QPushButton(tr("Add…"));
    add->setProperty("primary", true);
    auto *buttons = new QHBoxLayout;
    buttons->setSpacing(t.gap);
    for (QPushButton *button : {add, m_edit, m_remove})
        buttons->addWidget(button);
    buttons->addWidget(m_problem, 1);
    m_problem->setTextFormat(Qt::PlainText);
    const auto recolor = [this] {
        QPalette palette;
        palette.setColor(QPalette::WindowText, tokens().s5);
        m_problem->setPalette(palette);
    };
    recolor();
    connect(themeNotifier(), &ThemeNotifier::changed, this, recolor);

    auto *all = new QVBoxLayout(this);
    all->setContentsMargins(16, 14, 16, 14);
    all->setSpacing(12);
    all->addWidget(text);
    all->addLayout(buttons);
    all->addWidget(m_table, 1);

    connect(add, &QPushButton::clicked, this, [this] {
        if (const auto rule = ask({}))
            this->add(*rule);
    });
    const auto edit = [this] {
        const int row = m_table->currentRow();
        if (row < 0)
            return;
        if (const auto rule = ask(m_rules[row])) {
            m_rules[row] = *rule;
            store();
        }
    };
    connect(m_edit, &QPushButton::clicked, this, edit);
    connect(m_table, &QTableWidget::cellDoubleClicked, this, edit);
    connect(m_remove, &QPushButton::clicked, this, [this] { remove(m_table->currentRow()); });
    connect(m_table, &QTableWidget::itemSelectionChanged, this, [this] {
        const bool chosen = m_table->currentRow() >= 0;
        m_edit->setEnabled(chosen);
        m_remove->setEnabled(chosen);
    });
    connect(m_table, &QTableWidget::itemChanged, this, [this](const QTableWidgetItem *item) {
        if (item->column() != 0 || m_rules[item->row()].enabled == (item->checkState() == Qt::Checked))
            return;
        m_rules[item->row()].enabled = item->checkState() == Qt::Checked;
        store();
    });
    connect(core, &CoreClient::scopeChanged, this, [this] {
        if (!m_storing)
            load();
    });
    load();
}

void ScopePage::load()
{
    m_rules = m_core->scope();
    show();
}

void ScopePage::store()
{
    const QScopedValueRollback storing(m_storing, true);
    m_core->setScope(m_rules);
    show();
}

void ScopePage::add(const ScopeRule &rule)
{
    m_rules << rule;
    store();
}

void ScopePage::remove(int index)
{
    if (index < 0 || index >= m_rules.size())
        return;
    m_rules.removeAt(index);
    store();
}

QString ScopePage::problemText() const
{
    return m_problem->text();
}

void ScopePage::show()
{
    const QSignalBlocker quiet(m_table);
    m_problem->clear();
    m_table->setRowCount(int(m_rules.size()));
    for (int row = 0; row < m_rules.size(); ++row) {
        const ScopeRule &rule = m_rules[row];
        auto *kind = new QTableWidgetItem(rule.include ? tr("Include") : tr("Exclude"));
        kind->setFlags(kind->flags() | Qt::ItemIsUserCheckable);
        kind->setCheckState(rule.enabled ? Qt::Checked : Qt::Unchecked);
        auto *address = new QTableWidgetItem(rule.text);
        address->setFont(tokens().mono);
        m_table->setItem(row, 0, kind);
        m_table->setItem(row, 1, address);
        m_table->setItem(row, 2, new QTableWidgetItem(rule.regex ? tr("Regular expression") : tr("Start of address")));
        if (const QString problem = CoreClient::scopeProblem(rule); !problem.isEmpty() && rule.enabled) {
            address->setForeground(tokens().s5);
            m_problem->setText(tr("Rule %1 matches nothing: %2").arg(row + 1).arg(problem));
        }
    }
    const bool chosen = m_table->currentRow() >= 0 && m_table->currentRow() < m_rules.size();
    m_edit->setEnabled(chosen);
    m_remove->setEnabled(chosen);
}

std::optional<ScopeRule> ScopePage::ask(const ScopeRule &rule)
{
    QDialog dialog(this);
    dialog.setWindowTitle(tr("Scope rule"));
    dialog.setMinimumWidth(520);
    auto *form = new QFormLayout(&dialog);
    form->setContentsMargins(20, 18, 20, 14);
    form->setVerticalSpacing(10);
    auto *kind = new QComboBox;
    kind->addItems({tr("Include"), tr("Exclude")});
    kind->setCurrentIndex(rule.include ? 0 : 1);
    auto *text = new QLineEdit(rule.text);
    text->setPlaceholderText(tr("https://example.com/"));
    auto *regex = new QCheckBox(tr("Regular expression for the whole address"));
    regex->setChecked(rule.regex);
    auto *problem = new QLabel;
    problem->setWordWrap(true);
    problem->setTextFormat(Qt::PlainText);
    problem->setPalette(m_problem->palette());
    auto *buttons = new QDialogButtonBox(QDialogButtonBox::Ok | QDialogButtonBox::Cancel);
    buttons->button(QDialogButtonBox::Ok)->setProperty("primary", true);
    form->addRow(tr("Rule"), kind);
    form->addRow(tr("Address"), text);
    form->addRow(QString(), regex);
    form->addRow(QString(), problem);
    form->addRow(buttons);
    connect(buttons, &QDialogButtonBox::accepted, &dialog, &QDialog::accept);
    connect(buttons, &QDialogButtonBox::rejected, &dialog, &QDialog::reject);
    const auto current = [&] { return ScopeRule{rule.enabled, kind->currentIndex() == 0, text->text().trimmed(), regex->isChecked()}; };
    const auto check = [&] {
        const QString wrong = CoreClient::scopeProblem(current());
        problem->setText(text->text().isEmpty() ? QString() : wrong);
        buttons->button(QDialogButtonBox::Ok)->setEnabled(wrong.isEmpty());
    };
    connect(text, &QLineEdit::textChanged, &dialog, check);
    connect(regex, &QCheckBox::toggled, &dialog, check);
    check();
    text->setFocus();
    return dialog.exec() == QDialog::Accepted ? std::optional(current()) : std::nullopt;
}

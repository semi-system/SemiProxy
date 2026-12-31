#include "ScopePage.h"

#include "CoreClient.h"
#include "RuleList.h"

#include <QCheckBox>
#include <QComboBox>
#include <QDialog>
#include <QDialogButtonBox>
#include <QFormLayout>
#include <QLabel>
#include <QLineEdit>
#include <QPushButton>
#include <QScopedValueRollback>
#include <QVBoxLayout>

using namespace Qt::StringLiterals;

ScopePage::ScopePage(CoreClient *core, QWidget *parent)
    : QWidget(parent), m_core(core),
      m_list(new RuleList(tr("What you are working on. The history and Intercept can leave out everything else. A rule is the start of an "
                             "address, such as https://example.com/api; without https:// it means both kinds, and *.example.com means every "
                             "host below it. Without a rule that includes something, everything is in scope that is not excluded."),
                          {{tr("Rule"), 130}, {tr("Address"), 0, true}, {tr("Kind"), 160}}, false))
{
    auto *all = new QVBoxLayout(this);
    all->setContentsMargins(0, 0, 0, 0);
    all->addWidget(m_list);

    connect(m_list, &RuleList::addWanted, this, [this] {
        if (const auto rule = ask({}))
            add(*rule);
    });
    connect(m_list, &RuleList::editWanted, this, [this](int row) {
        const ScopeRule before = m_rules[row];
        if (const auto rule = ask(before); rule && m_rules.value(row) == before) {
            m_rules[row] = *rule;
            store();
        }
    });
    connect(m_list, &RuleList::removeWanted, this, &ScopePage::remove);
    connect(m_list, &RuleList::toggled, this, [this](int row, bool on) {
        m_rules[row].enabled = on;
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
    return m_list->problemText();
}

void ScopePage::show()
{
    QList<RuleList::Row> rows;
    for (const ScopeRule &rule : std::as_const(m_rules)) {
        rows.append({rule.enabled,
                     {rule.include ? tr("Include") : tr("Exclude"), rule.text, rule.regex ? tr("Regular expression") : tr("Start of address")},
                     CoreClient::scopeProblem(rule)});
    }
    m_list->setRows(rows);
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
    problem->setForegroundRole(QPalette::PlaceholderText);
    auto *buttons = new QDialogButtonBox(QDialogButtonBox::Ok | QDialogButtonBox::Cancel);
    buttons->button(QDialogButtonBox::Ok)->setProperty("primary", true);
    form->addRow(tr("Rule"), kind);
    form->addRow(tr("Address"), text);
    form->addRow(QString(), regex);
    form->addRow(QString(), problem);
    form->addRow(buttons);
    connect(buttons, &QDialogButtonBox::accepted, &dialog, &QDialog::accept);
    connect(buttons, &QDialogButtonBox::rejected, &dialog, &QDialog::reject);
    // Another project has other rules.
    connect(m_core, &CoreClient::projectChanged, &dialog, &QDialog::reject);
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

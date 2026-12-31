#include "ReplacePage.h"

#include "CoreClient.h"
#include "RuleList.h"
#include "Tokens.h"

#include <QCheckBox>
#include <QComboBox>
#include <QDialog>
#include <QDialogButtonBox>
#include <QFormLayout>
#include <QLabel>
#include <QLineEdit>
#include <QPushButton>
#include <QVBoxLayout>

using namespace Qt::StringLiterals;

// In the order of the choices when a rule is made, which is the one of Burp.
static const QList<std::pair<bool, ReplaceRule::Part>> kinds{
    {false, ReplaceRule::Header},    {false, ReplaceRule::Body}, {false, ReplaceRule::FirstLine},
    {true, ReplaceRule::Header},     {true, ReplaceRule::Body},  {true, ReplaceRule::FirstLine},
};

static QString kindName(bool response, ReplaceRule::Part part)
{
    switch (part) {
    case ReplaceRule::Header:
        return response ? ReplacePage::tr("Response header") : ReplacePage::tr("Request header");
    case ReplaceRule::Body:
        return response ? ReplacePage::tr("Response body") : ReplacePage::tr("Request body");
    case ReplaceRule::FirstLine:
        break;
    }
    return response ? ReplacePage::tr("Response first line") : ReplacePage::tr("Request first line");
}

ReplacePage::ReplacePage(CoreClient *core, QWidget *parent)
    : QWidget(parent), m_core(core),
      m_list(new RuleList(tr("Changes every message that comes through the proxy, from the first rule to the last, before Intercept shows it. The "
                             "history keeps both what came and what was passed on."),
                          {{tr("What"), 180}, {tr("Match"), 0, true}, {tr("Replace"), 0, true}, {tr("Kind"), 140}, {tr("Comment"), 200}}, true)),
      m_inScope(new QCheckBox(tr("Only in scope")))
{
    m_list->addOption(m_inScope);
    auto *all = new QVBoxLayout(this);
    all->setContentsMargins(0, 0, 0, 0);
    all->addWidget(m_list);

    connect(m_list, &RuleList::addWanted, this, [this] {
        if (const auto rule = ask({}))
            add(*rule);
    });
    connect(m_list, &RuleList::editWanted, this, [this](int row) {
        const ReplaceRule before = m_rules[row];
        if (const auto rule = ask(before); rule && m_rules.value(row) == before) {
            m_rules[row] = *rule;
            store();
        }
    });
    connect(m_list, &RuleList::removeWanted, this, [this](int row) {
        m_rules.removeAt(row);
        store();
    });
    connect(m_list, &RuleList::moveWanted, this, [this](int from, int to) {
        m_rules.move(from, to);
        store();
    });
    connect(m_list, &RuleList::toggled, this, [this](int row, bool on) {
        m_rules[row].enabled = on;
        store();
    });
    connect(m_inScope, &QCheckBox::clicked, this, &ReplacePage::store);
    connect(core, &CoreClient::projectChanged, this, &ReplacePage::load);
    load();
}

void ReplacePage::load()
{
    bool inScope = false;
    m_rules = m_core->replaceRules(&inScope);
    m_inScope->setChecked(inScope);
    show();
}

void ReplacePage::store()
{
    m_core->setReplaceRules(m_rules, m_inScope->isChecked());
    show();
}

void ReplacePage::add(const ReplaceRule &rule)
{
    m_rules << rule;
    store();
}

QString ReplacePage::problemText() const
{
    return m_list->problemText();
}

void ReplacePage::show()
{
    QList<RuleList::Row> rows;
    for (const ReplaceRule &rule : std::as_const(m_rules)) {
        rows.append({rule.enabled,
                     {kindName(rule.response, rule.part), rule.find, rule.with, rule.regex ? tr("Regular expression") : tr("Text"), rule.comment},
                     CoreClient::replaceProblem(rule)});
    }
    m_list->setRows(rows);
}

std::optional<ReplaceRule> ReplacePage::ask(const ReplaceRule &rule)
{
    QDialog dialog(this);
    dialog.setWindowTitle(tr("Match and replace rule"));
    dialog.setMinimumWidth(560);
    auto *form = new QFormLayout(&dialog);
    form->setContentsMargins(20, 18, 20, 14);
    form->setVerticalSpacing(10);
    auto *kind = new QComboBox;
    kind->setObjectName(u"kind"_s);
    for (const auto &[response, part] : kinds)
        kind->addItem(kindName(response, part));
    kind->setCurrentIndex(int(kinds.indexOf(std::pair(rule.response, rule.part))));
    auto *find = new QLineEdit(rule.find), *with = new QLineEdit(rule.with), *comment = new QLineEdit(rule.comment);
    find->setObjectName(u"find"_s);
    with->setObjectName(u"with"_s);
    for (QLineEdit *edit : {find, with})
        edit->setFont(tokens().mono);
    auto *regex = new QCheckBox(tr("Regular expression, with $1 for its first group"));
    regex->setChecked(rule.regex);
    auto *problem = new QLabel;
    problem->setWordWrap(true);
    problem->setTextFormat(Qt::PlainText);
    problem->setForegroundRole(QPalette::PlaceholderText);
    auto *buttons = new QDialogButtonBox(QDialogButtonBox::Ok | QDialogButtonBox::Cancel);
    buttons->button(QDialogButtonBox::Ok)->setProperty("primary", true);
    form->addRow(tr("What"), kind);
    form->addRow(tr("Match"), find);
    form->addRow(tr("Replace"), with);
    form->addRow(QString(), regex);
    form->addRow(tr("Comment"), comment);
    form->addRow(QString(), problem);
    form->addRow(buttons);
    connect(buttons, &QDialogButtonBox::accepted, &dialog, &QDialog::accept);
    connect(buttons, &QDialogButtonBox::rejected, &dialog, &QDialog::reject);
    // Another project has other rules.
    connect(m_core, &CoreClient::projectChanged, &dialog, &QDialog::reject);
    const auto current = [&] {
        const auto &[response, part] = kinds[kind->currentIndex()];
        return ReplaceRule{rule.enabled, response, part, find->text(), with->text(), regex->isChecked(), comment->text()};
    };
    const auto check = [&] {
        const bool header = kinds[kind->currentIndex()].second == ReplaceRule::Header;
        find->setPlaceholderText(header ? tr("User-Agent: old, or empty to add a header") : QString());
        with->setPlaceholderText(header ? tr("User-Agent: new, or empty to remove the header") : QString());
        const QString wrong = CoreClient::replaceProblem(current());
        problem->setText(wrong);
        buttons->button(QDialogButtonBox::Ok)->setEnabled(wrong.isEmpty());
    };
    connect(kind, &QComboBox::currentIndexChanged, &dialog, check);
    connect(find, &QLineEdit::textChanged, &dialog, check);
    connect(with, &QLineEdit::textChanged, &dialog, check);
    connect(regex, &QCheckBox::toggled, &dialog, check);
    check();
    find->setFocus();
    return dialog.exec() == QDialog::Accepted ? std::optional(current()) : std::nullopt;
}

#include "RuleDialog.h"

#include "CoreClient.h"
#include "Tokens.h"

#include <QComboBox>
#include <QDialogButtonBox>
#include <QFormLayout>
#include <QLabel>
#include <QLineEdit>
#include <QPushButton>

using namespace Qt::StringLiterals;

enum Kind { Prefix, Suffix, Replace, Case, Encode, Decode, Hash };

static const QStringList CODECS{u"url"_s, u"urlall"_s, u"html"_s, u"base64"_s, u"hex"_s};

QString RuleDialog::codecName(const QString &codec)
{
    static const QHash<QString, QString> names{{u"url"_s, tr("URL")}, {u"urlall"_s, tr("URL, every character")},
                                               {u"html"_s, tr("HTML")}, {u"base64"_s, tr("Base64")},
                                               {u"hex"_s, tr("Hex")}};
    return names.value(codec, codec);
}

std::optional<QJsonObject> RuleDialog::ask(const QJsonObject &rule, QWidget *parent)
{
    RuleDialog dialog(rule, parent);
    if (dialog.exec() != QDialog::Accepted)
        return {};
    QJsonObject changed = dialog.rule();
    if (rule[u"off"_s].toBool())
        changed[u"off"_s] = true;
    return changed;
}

RuleDialog::RuleDialog(const QJsonObject &rule, QWidget *parent)
    : QDialog(parent), m_kind(new QComboBox), m_choice(new QComboBox), m_text(new QLineEdit), m_with(new QLineEdit), m_form(new QFormLayout(this))
{
    setWindowTitle(rule.isEmpty() ? tr("Add a rule") : tr("Edit the rule"));
    setMinimumWidth(460);
    m_kind->setObjectName(u"kind"_s);
    m_choice->setObjectName(u"choice"_s);
    m_text->setObjectName(u"text"_s);
    m_with->setObjectName(u"with"_s);
    m_text->setFont(tokens().mono);
    m_with->setFont(tokens().mono);
    m_kind->addItems({tr("Add prefix"), tr("Add suffix"), tr("Match and replace"), tr("Modify case"), tr("Encode"), tr("Decode"), tr("Hash")});
    auto *buttons = new QDialogButtonBox(QDialogButtonBox::Ok | QDialogButtonBox::Cancel);
    buttons->button(QDialogButtonBox::Ok)->setProperty("primary", true);
    m_form->setContentsMargins(20, 18, 20, 14);
    m_form->setVerticalSpacing(10);
    m_form->addRow(tr("Rule"), m_kind);
    m_form->addRow(tr("Text"), m_text);
    m_form->addRow(tr("Replace with"), m_with);
    m_form->addRow(tr("As"), m_choice);
    m_form->addRow(buttons);
    connect(buttons, &QDialogButtonBox::accepted, this, &QDialog::accept);
    connect(buttons, &QDialogButtonBox::rejected, this, &QDialog::reject);
    connect(m_kind, &QComboBox::currentIndexChanged, this, &RuleDialog::show);

    const QString name = rule[u"kind"_s].toString();
    const QHash<QString, int> kinds{{u"suffix"_s, Suffix}, {u"replace"_s, Replace}, {u"upper"_s, Case}, {u"lower"_s, Case},
                                    {u"encode"_s, Encode}, {u"decode"_s, Decode},   {u"hash"_s, Hash}};
    const int kind = kinds.value(name, Prefix);
    m_kind->setCurrentIndex(kind);
    show(kind);
    m_text->setText(rule[kind == Replace ? u"pattern"_s : u"text"_s].toString());
    m_with->setText(rule[u"with"_s].toString());
    const QString choice = kind == Case ? name : kind == Hash ? rule[u"name"_s].toString() : rule[u"codec"_s].toString();
    m_choice->setCurrentIndex(std::max(0, m_choice->findData(choice)));
}

void RuleDialog::show(int kind)
{
    m_form->setRowVisible(m_text, kind <= Replace);
    m_form->setRowVisible(m_with, kind == Replace);
    m_form->setRowVisible(m_choice, kind >= Case);
    m_text->setPlaceholderText(kind == Replace ? tr("A regular expression") : QString());
    m_with->setPlaceholderText(tr("$1 is its first group"));
    m_choice->clear();
    if (kind == Case) {
        m_choice->addItem(tr("Upper case"), u"upper"_s);
        m_choice->addItem(tr("Lower case"), u"lower"_s);
    } else if (kind == Hash) {
        for (const QString &name : CoreClient::hashNames())
            m_choice->addItem(name, name);
    } else if (kind >= Encode) {
        for (const QString &codec : CODECS) {
            // Undoing it is the same for both.
            if (kind == Encode || codec != u"urlall"_s)
                m_choice->addItem(codecName(codec), codec);
        }
    }
    adjustSize();
}

QJsonObject RuleDialog::rule() const
{
    const QString choice = m_choice->currentData().toString();
    switch (m_kind->currentIndex()) {
    case Prefix: return {{u"kind"_s, u"prefix"_s}, {u"text"_s, m_text->text()}};
    case Suffix: return {{u"kind"_s, u"suffix"_s}, {u"text"_s, m_text->text()}};
    case Replace: return {{u"kind"_s, u"replace"_s}, {u"pattern"_s, m_text->text()}, {u"with"_s, m_with->text()}};
    case Case: return {{u"kind"_s, choice}};
    case Encode: return {{u"kind"_s, u"encode"_s}, {u"codec"_s, choice}};
    case Decode: return {{u"kind"_s, u"decode"_s}, {u"codec"_s, choice}};
    default: return {{u"kind"_s, u"hash"_s}, {u"name"_s, choice}};
    }
}

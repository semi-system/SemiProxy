#pragma once

#include <QDialog>
#include <QJsonObject>

#include <optional>

class QComboBox;
class QFormLayout;
class QLineEdit;

// One rule of the payload processing.
class RuleDialog : public QDialog
{
    Q_OBJECT

public:
    // Nothing if it was cancelled. Without a rule it is a new one.
    static std::optional<QJsonObject> ask(const QJsonObject &rule, QWidget *parent);
    static QString codecName(const QString &codec);

private:
    RuleDialog(const QJsonObject &rule, QWidget *parent);
    QJsonObject rule() const;
    void show(int kind);

    QComboBox *m_kind, *m_choice;
    QLineEdit *m_text, *m_with;
    QFormLayout *m_form;
};

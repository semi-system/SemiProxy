#pragma once

#include <QJsonObject>
#include <QWidget>

class QCheckBox;
class QComboBox;
class QLabel;
class QLineEdit;
class QListWidget;
class QPlainTextEdit;
class QPushButton;
class QSpinBox;
class QStackedWidget;

// One payload set: where its payloads come from and what is done with them.
class PayloadPanel : public QWidget
{
    Q_OBJECT

public:
    explicit PayloadPanel(QWidget *parent = nullptr);

    QJsonObject set() const;
    void show(const QJsonObject &set);
    static QJsonObject emptySet();

signals:
    void changed();

private:
    void makeSources();
    void makeSteps();
    void addStep(const QJsonObject &step);
    void showSteps();
    static QString describe(const QJsonObject &step);

    QComboBox *m_kind;
    QStackedWidget *m_sources;
    QPlainTextEdit *m_items;
    QLineEdit *m_path;
    QSpinBox *m_from, *m_to, *m_step, *m_digits;
    QLineEdit *m_alphabet;
    QSpinBox *m_min, *m_max;
    QSpinBox *m_count;
    QCheckBox *m_endless;
    QListWidget *m_steps;
    QPushButton *m_removeStep, *m_upStep;
    QCheckBox *m_encode;
    QLineEdit *m_signs;
    QList<QJsonObject> m_stepList;
    bool m_loading = false;
};

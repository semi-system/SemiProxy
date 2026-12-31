#pragma once

#include <QJsonObject>
#include <QWidget>

class QCheckBox;
class QComboBox;
class QFormLayout;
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
    void addHead(const QString &name, QWidget *widget); // above everything else
    void setRequestCount(const QString &text);
    QString payloadCountText() const;
    QString loadItems(const QString &path); // adds what is in the file, or tells why not

signals:
    void changed();

private:
    void makeSources();
    void makeSteps();
    void replaceItems(const QString &text);
    void addItems(QString text);
    void removeItems();
    void showSteps();
    void updateButtons();
    void showCount();
    static QString describe(const QJsonObject &step);

    QComboBox *m_kind;
    QStackedWidget *m_sources;
    QPlainTextEdit *m_items;
    QLineEdit *m_path;
    QLineEdit *m_from, *m_to, *m_step; // larger numbers than a spin box has
    QSpinBox *m_digits;
    QLineEdit *m_alphabet;
    QSpinBox *m_min, *m_max;
    QSpinBox *m_count;
    QCheckBox *m_endless;
    QListWidget *m_steps;
    QPushButton *m_editStep, *m_removeStep, *m_upStep, *m_downStep;
    QFormLayout *m_head;
    QLabel *m_payloadCount, *m_requestCount;
    QCheckBox *m_encode;
    QLineEdit *m_signs;
    QList<QJsonObject> m_stepList;
};

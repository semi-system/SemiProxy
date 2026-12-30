#pragma once

#include <QWidget>

#include <functional>

class QVBoxLayout;

// What people should know and may act on, without anything standing in their way.
class BannerBar : public QWidget
{
    Q_OBJECT

public:
    struct Action
    {
        QString name;
        std::function<void()> run;
    };

    explicit BannerBar(QWidget *parent = nullptr);

    // Takes the place of an earlier one with the same id.
    void show(const QString &id, const QString &text, const QList<Action> &actions, bool canBeDismissed = true);
    void remove(const QString &id);

    QStringList texts() const;
    QStringList buttons() const;
    void press(const QString &button);

private:
    QWidget *find(const QString &id) const;

    QVBoxLayout *m_list;
};

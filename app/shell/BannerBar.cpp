#include "BannerBar.h"

#include "Tokens.h"

#include <QHBoxLayout>
#include <QLabel>
#include <QPainter>
#include <QPushButton>
#include <QVBoxLayout>

using namespace Qt::StringLiterals;

namespace {

class Banner : public QWidget
{
public:
    using QWidget::QWidget;

protected:
    void paintEvent(QPaintEvent *) override
    {
        QPainter painter(this);
        painter.fillRect(rect(), tokens().raise);
        painter.fillRect(QRect(0, height() - 1, width(), 1), tokens().line);
        painter.fillRect(QRect(0, 0, 3, height()), tokens().s4);
    }
};

} // namespace

BannerBar::BannerBar(QWidget *parent) : QWidget(parent), m_list(new QVBoxLayout(this))
{
    m_list->setContentsMargins(0, 0, 0, 0);
    m_list->setSpacing(0);
}

void BannerBar::show(const QString &id, const QString &text, const QList<Action> &actions, bool canBeDismissed)
{
    remove(id);
    auto *banner = new Banner;
    banner->setObjectName(id);
    auto *row = new QHBoxLayout(banner);
    row->setContentsMargins(15, 6, 12, 7);
    row->setSpacing(tokens().gap);
    auto *label = new QLabel(text);
    label->setTextFormat(Qt::PlainText); // It may have something in it that a server has sent.
    label->setWordWrap(true);
    row->addWidget(label, 1);
    for (const Action &action : actions) {
        auto *button = new QPushButton(action.name);
        connect(button, &QPushButton::clicked, this, [this, id, run = action.run] {
            remove(id);
            run();
        });
        row->addWidget(button);
    }
    if (canBeDismissed) {
        auto *dismiss = new QPushButton(tr("Dismiss"));
        dismiss->setProperty("flat", true);
        connect(dismiss, &QPushButton::clicked, this, [this, id] { remove(id); });
        row->addWidget(dismiss);
    }
    m_list->addWidget(banner);
}

QWidget *BannerBar::find(const QString &id) const
{
    return findChild<QWidget *>(id, Qt::FindDirectChildrenOnly);
}

void BannerBar::remove(const QString &id)
{
    if (QWidget *banner = find(id)) {
        banner->setObjectName(QString()); // It is not there any more, although a button of it may still be pressed.
        banner->hide();
        m_list->removeWidget(banner);
        banner->deleteLater();
    }
}

QStringList BannerBar::texts() const
{
    QStringList texts;
    for (int i = 0; i < m_list->count(); ++i)
        texts << m_list->itemAt(i)->widget()->findChild<QLabel *>()->text();
    return texts;
}

QStringList BannerBar::buttons() const
{
    QStringList names;
    for (int i = 0; i < m_list->count(); ++i) {
        for (const QPushButton *button : m_list->itemAt(i)->widget()->findChildren<QPushButton *>())
            names << button->text();
    }
    return names;
}

void BannerBar::press(const QString &name)
{
    for (int i = 0; i < m_list->count(); ++i) {
        for (QPushButton *button : m_list->itemAt(i)->widget()->findChildren<QPushButton *>()) {
            if (button->text() == name)
                return button->click();
        }
    }
}

#pragma once

#include <QAbstractScrollArea>
#include <QByteArray>

// The bytes by their numbers. Only what can be seen is ever turned into text.
class HexView : public QAbstractScrollArea
{
    Q_OBJECT

public:
    explicit HexView(QWidget *parent = nullptr);

    void setBytes(const QByteArray &bytes, bool keepPlace = false);
    static QString lineOf(const QByteArray &bytes, qsizetype line);

protected:
    void paintEvent(QPaintEvent *event) override;
    void resizeEvent(QResizeEvent *event) override;

private:
    int lineHeight() const;
    void fitScrollBars();

    QByteArray m_bytes;
};

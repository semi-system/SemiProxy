#include "AppSettings.h"

#include <QSettings>

using namespace Qt::StringLiterals;

static const qsizetype RECENT = 8;

AppSettings AppSettings::load()
{
    const QSettings store;
    AppSettings settings;
    settings.listeners = store.value(u"proxy/listeners"_s, settings.listeners).toStringList();
    settings.passthrough = store.value(u"proxy/passthrough"_s).toStringList();
    settings.http2 = store.value(u"proxy/http2"_s, true).toBool();
    settings.upstream.socks = store.value(u"upstream/socks"_s).toBool();
    settings.upstream.host = store.value(u"upstream/host"_s).toString();
    settings.upstream.port = quint16(store.value(u"upstream/port"_s, settings.upstream.port).toUInt());
    settings.upstream.user = store.value(u"upstream/user"_s).toString();
    settings.upstream.password = store.value(u"upstream/password"_s).toString();
    settings.upstream.except = store.value(u"upstream/except"_s).toStringList();
    settings.bodyLimitMb = std::clamp(store.value(u"storage/bodyLimitMb"_s, settings.bodyLimitMb).toInt(), 1, 900);
    settings.browser = store.value(u"browser/path"_s).toString();
    settings.recentProjects = store.value(u"projects/recent"_s).toStringList();
    return settings;
}

void AppSettings::save() const
{
    QSettings store;
    store.setValue(u"proxy/listeners"_s, listeners);
    store.setValue(u"proxy/passthrough"_s, passthrough);
    store.setValue(u"proxy/http2"_s, http2);
    store.setValue(u"upstream/socks"_s, upstream.socks);
    store.setValue(u"upstream/host"_s, upstream.host);
    store.setValue(u"upstream/port"_s, upstream.port);
    store.setValue(u"upstream/user"_s, upstream.user);
    store.setValue(u"upstream/password"_s, upstream.password);
    store.setValue(u"upstream/except"_s, upstream.except);
    store.setValue(u"storage/bodyLimitMb"_s, bodyLimitMb);
    store.setValue(u"browser/path"_s, browser);
    store.setValue(u"projects/recent"_s, recentProjects);
}

void AppSettings::addRecent(const QString &path)
{
    recentProjects.removeAll(path);
    recentProjects.prepend(path);
    recentProjects.resize(std::min(recentProjects.size(), RECENT));
}

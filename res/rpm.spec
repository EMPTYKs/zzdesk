Name:       zzdesk
Version:    1.5.5
Release:    0
Summary:    RPM package
License:    GPL-3.0
URL:        https://zzdesk.com
Vendor:     zzdesk <info@zzdesk.com>
Requires:   gtk3 libxcb libXfixes alsa-lib libva2 gstreamer1-plugins-base
Recommends: libayatana-appindicator-gtk3 libxdo

# https://docs.fedoraproject.org/en-US/packaging-guidelines/Scriptlets/

%description
The best open-source remote desktop client software, written in Rust.

%prep
# we have no source, so nothing here

%build
# we have no source, so nothing here

%global __python %{__python3}

%install
mkdir -p %{buildroot}/usr/bin/
mkdir -p %{buildroot}/usr/share/zzdesk/
mkdir -p %{buildroot}/usr/share/zzdesk/files/
mkdir -p %{buildroot}/usr/share/icons/hicolor/256x256/apps/
mkdir -p %{buildroot}/usr/share/icons/hicolor/scalable/apps/
install -m 755 $HBB/target/release/zzdesk %{buildroot}/usr/bin/zzdesk
install $HBB/libsciter-gtk.so %{buildroot}/usr/share/zzdesk/libsciter-gtk.so
install $HBB/res/zzdesk.service %{buildroot}/usr/share/zzdesk/files/
install $HBB/res/128x128@2x.png %{buildroot}/usr/share/icons/hicolor/256x256/apps/zzdesk.png
install $HBB/res/scalable.svg %{buildroot}/usr/share/icons/hicolor/scalable/apps/zzdesk.svg
install $HBB/res/zzdesk.desktop %{buildroot}/usr/share/zzdesk/files/
install $HBB/res/zzdesk-link.desktop %{buildroot}/usr/share/zzdesk/files/

%files
/usr/bin/zzdesk
/usr/share/zzdesk/libsciter-gtk.so
/usr/share/zzdesk/files/zzdesk.service
/usr/share/icons/hicolor/256x256/apps/zzdesk.png
/usr/share/icons/hicolor/scalable/apps/zzdesk.svg
/usr/share/zzdesk/files/zzdesk.desktop
/usr/share/zzdesk/files/zzdesk-link.desktop
/usr/share/zzdesk/files/__pycache__/*

%changelog
# let's skip this for now

%pre
# can do something for centos7
case "$1" in
  1)
    # for install
  ;;
  2)
    # for upgrade
    systemctl stop zzdesk || true
  ;;
esac

%post
cp /usr/share/zzdesk/files/zzdesk.service /etc/systemd/system/zzdesk.service
cp /usr/share/zzdesk/files/zzdesk.desktop /usr/share/applications/
cp /usr/share/zzdesk/files/zzdesk-link.desktop /usr/share/applications/
systemctl daemon-reload
systemctl enable zzdesk
systemctl start zzdesk
update-desktop-database

%preun
case "$1" in
  0)
    # for uninstall
    systemctl stop zzdesk || true
    systemctl disable zzdesk || true
    rm /etc/systemd/system/zzdesk.service || true
  ;;
  1)
    # for upgrade
  ;;
esac

%postun
case "$1" in
  0)
    # for uninstall
    rm /usr/share/applications/zzdesk.desktop || true
    rm /usr/share/applications/zzdesk-link.desktop || true
    update-desktop-database
  ;;
  1)
    # for upgrade
  ;;
esac

%global debug_package %{nil}

# scripts/build-rpm passes the version of the binary it packages.
%{!?hushroom_version:%global hushroom_version 0.1.6}

Name:           hushroom
Version:        %{hushroom_version}
Release:        1%{?dist}
Summary:        Sovereign E2EE Cordn MLS desktop messenger with LiveKit calls

License:        GPL-3.0-or-later
URL:            https://github.com/aljazceru/hushroom
Source0:        hushroom-%{version}.tar.gz

ExclusiveArch:  x86_64

BuildRequires:  binutils
BuildRequires:  desktop-file-utils

# Libraries loaded with dlopen, which RPM's automatic dependency scan misses.
Requires:       libvulkan.so.1()(64bit)
Requires:       libwayland-client.so.0()(64bit)
Requires:       libwayland-egl.so.1()(64bit)
Requires:       libEGL.so.1()(64bit)
Requires:       libGL.so.1()(64bit)
Requires:       libgbm.so.1()(64bit)
Requires:       libdrm.so.2()(64bit)
Requires:       libva.so.2()(64bit)
Requires:       libX11.so.6()(64bit)
Requires:       libXext.so.6()(64bit)
Requires:       libXfixes.so.3()(64bit)
Requires:       libXrandr.so.2()(64bit)
Requires:       libXdamage.so.1()(64bit)
Requires:       libXcomposite.so.1()(64bit)
Requires:       libfontconfig.so.1()(64bit)
Requires:       libdbus-1.so.3()(64bit)
Recommends:     libpipewire-0.3.so.0()(64bit)
Recommends:     libasound.so.2()(64bit)
Recommends:     xdg-desktop-portal%{?_isa}
Recommends:     hicolor-icon-theme

%description
Hushroom is a native GPUI desktop messenger for sovereign Cordn MLS messaging,
coordinators, and end-to-end encrypted LiveKit voice and video calls, with
Blossom encrypted media.

%prep
%setup -q -n hushroom-%{version}

%build
# scripts/build-rpm compiles the binary on Fedora before calling rpmbuild.

%install
install -Dpm 0755 bin/hushroom %{buildroot}%{_bindir}/hushroom
install -Dpm 0644 packaging/linux/org.hivetalk.Hushroom.desktop %{buildroot}%{_datadir}/applications/org.hivetalk.Hushroom.desktop
install -Dpm 0644 packaging/icon.svg %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/org.hivetalk.Hushroom.svg
install -Dpm 0644 packaging/linux/org.hivetalk.Hushroom.png %{buildroot}%{_datadir}/icons/hicolor/256x256/apps/org.hivetalk.Hushroom.png
install -Dpm 0644 packaging/linux/org.hivetalk.Hushroom.metainfo.xml %{buildroot}%{_datadir}/metainfo/org.hivetalk.Hushroom.metainfo.xml

%check
desktop-file-validate %{buildroot}%{_datadir}/applications/org.hivetalk.Hushroom.desktop

%files
%license LICENSE
%doc README.md
%{_bindir}/hushroom
%{_datadir}/applications/org.hivetalk.Hushroom.desktop
%{_datadir}/icons/hicolor/scalable/apps/org.hivetalk.Hushroom.svg
%{_datadir}/icons/hicolor/256x256/apps/org.hivetalk.Hushroom.png
%{_datadir}/metainfo/org.hivetalk.Hushroom.metainfo.xml

%changelog
* Tue Dec 29 2026 Aljaz Ceru <4439523+aljazceru@users.noreply.github.com> - 0.1.6-1
- Add local Fedora RPM packaging.

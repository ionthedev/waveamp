%global debug_package %{nil}
%global _build_id_links none

Name:           waveamp
Version:        %{waveamp_version}
Release:        1
Summary:        Desktop music player with a playlist and equalizer
License:        MIT
ExclusiveArch:  x86_64 aarch64
Requires:       glibc >= 2.35, libgcc, alsa-lib
Requires:       libglvnd-egl, libglvnd-glx, libwayland-client, libxkbcommon, libxkbcommon-x11
Requires:       libX11, libXcursor, libXi, libXrandr, libxcb
Suggests:       xdg-desktop-portal
Suggests:       yt-dlp
AutoReqProv:    no

%description
Waveamp plays local music and provides a playlist, a ten-band equalizer,
and optional YouTube Music playback.

%install
mkdir -p "%{buildroot}"
cp -a "%{waveamp_payload}/." "%{buildroot}/"

%files
%{_bindir}/waveamp
%{_datadir}/applications/waveamp.desktop
%doc %{_datadir}/doc/waveamp
%license %{_datadir}/licenses/waveamp

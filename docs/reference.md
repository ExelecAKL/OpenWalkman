# NW-300A design notes

The supplied Music Player v3.0.4 archive was inventoried under REA evidence `ev_906719de3cddf547cea9ec9ff49c7e0f0c1fc3744c7af7ee18ebda7aaf4926ec`. The observations below come from static inspection of Android resources with Apktool, without executing the APKs.

* `res/layout-sw360dp/music_player_view.xml` centers a 240dp square sleeve. The 360dp transport row uses 64dp play and 48dp skip controls. `ic_audio_play_helpguide_play_control_icx1302` depicts thin rings and double-triangle skips. The player uses the cover as a color source in `res/layout/main_layout.xml`.
* `player_meta_data.xml` uses light track, artist and album text below the quality label. `player_seek_bar.xml` places elapsed time, position in queue and duration above the slider. The light and regular weights are 300 and 400 in `values/integers.xml`. The app uses Android system typography with no embedded TTF or OTF. Roboto is a match for stock Android. A device-specific font override is unknown.
* `values/colors.xml` defines A1 and C4 as #c0a565. The original background is black with an artwork dimmer. The Sound Adjustment package includes a ten-band equalizer and a direct output control. The Rust implementation has its own peaking filters, streaming decoder, native output and UI.
* The supplied Music Player and Sound Adjustment APK inventories live in `.reference`. JADX reported 81 errors per package, so the Java reconstructions are incomplete. No extracted Java, DEX or Sony DSP library is used in the native app. The personal build uses selected PNG control symbols, the Hi-Res mark, fallback art and cassette imagery from the supplied player in `native/assets/ui`.
* The supplied `sst-cufonfonts.zip` contains thirteen TrueType fonts. The local app loads SST Light 300 for track metadata, Regular 400 for body copy and lyrics, and Medium 500 for headings. The original APK did not establish SST as the device typeface. The SST files carry Monotype copyright and license notices. [Roboto](https://github.com/google/fonts/tree/main/ofl/roboto) remains a fallback with its OFL notice. Check distribution rights or replace the supplied resources before sharing this build.

## Adaptation

The gold symbol uses the unchanged `splash` path from the supplied `Walkman_logo_(2000).svg`. The wordmark path is omitted. `native/assets/icon.svg` contains the glass highlights and woven carbon texture. `native/assets/mark.svg` contains the isolated symbol on transparency. Run `node tools/icon.cjs` with FFmpeg and @resvg/resvg-js available to produce the Windows icon group, Android launcher images and square iOS icon.

In the supplied APK, `com/sony/songpal/localplayer/playbackservice/WmPlayer.java` references Android AudioTrack, native methods and Sony's IzmAudioClient. The APK inspection does not establish the behavior of all Walkman firmware. [WASAPI](https://learn.microsoft.com/en-us/windows/win32/coreaudio/wasapi) is the independent Windows output path in this project.

The [Sony playback screen](https://helpguide.sony.net/dmp/1301/v1/en/contents/TP1000733553.html) and [navigation guide](https://helpguide.sony.net/dmp/1301/v1/en/contents/TP1000733527.html) informed the layout. A wide window places the queue beside the artwork. The warm HR accent returns in a moving gold highlight on timed lyrics and playback progress.

The native renderer takes cues from [Meet Liquid Glass](https://developer.apple.com/videos/play/wwdc2025/219/) and [Apple's material guidance](https://developer.apple.com/design/human-interface-guidelines/materials). A transparent center preserves the actual backdrop. At the edge, a mesh resamples the album-driven color field at displaced coordinates. Local shadows separate bright controls from the cover colors. Reflections follow pointer and touch movement. This is a custom cross-platform material and does not call Apple's private compositor.

```
phone                 desktop
[mark      actions]    [mark                           actions]
[     record      ]    [         record       | queue library sound ]
[   title       ☆ ]    [     title          ☆ | art  title     time ]
[ 0:00  1/10 3:20 ]    [ 0:00    1/10   3:20  |      artist         ]
[     controls    ]    [        controls      | ...                 ]
[ play queue ...  ]
```

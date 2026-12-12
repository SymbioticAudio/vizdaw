# Windows gaps (after Windows step 2)

What the shared crates and the app don't do, or don't test, on Windows after
step 2 (plan `docs/superpowers/plans/2026-12-09-windows-app.md`, which
followed step 1's `docs/superpowers/plans/2026-12-07-windows-shared-code.md`).
Step 2 made the app, live audio (WASAPI), MIDI (WinMM) and plug-in editors
work on Windows; every row that waited for *Approach B*, *Audio/MIDI* or
*Editors* is now **Done** (with its test) or names the later step and why.
The checks that need a real device are in `docs/testing/manual-checks.md`
("Windows (lab PC)") and `docs/testing/windows-lab-pc.md`. The
`windows-latest` CI job builds, clippies (`-D warnings`) and tests the
in-scope crates on `x86_64-pc-windows-msvc` and gates merges; everything it
skips is here, by name.

**Kinds.** *Skipped test*: a test marked `#[cfg_attr(windows, ignore = "…")]`,
so it shows as ignored on Windows. *Unix-only test*: a test compiled only on
macOS or Linux (`#[cfg(unix)]` and the like), so Windows never lists it.
*Not available on Windows yet*: a feature that answers with that message.
*Known limit*: a Windows behaviour that works but is weaker or different, or a
review minor left for later.

**Fixed by** names the later step that removes the gap:

- **Approach B**: the `platform-windows` skeleton and the interface
  (`vizdaw-gpui`) built and run on Windows, with `vizctl launch` and the
  external editor launch.
- **Audio/MIDI**: Windows audio and MIDI in `platform-windows`.
- **Editors**: plug-in editor windows on Windows (Win32 parent windows, the
  editors' run loop).
- **Installer**: the installer and signing, and the release hardening done
  before Windows ships.
- **Tests (with approach B)**: test work only (a Windows twin, or a split so
  the rest of a test runs). It needs no product change and goes with
  approach B's first slice.
- **None**: nothing to do. The test is about another platform, or a Windows
  twin covers the same behaviour.

How the lists were made (re-run at the Task 13 commit), so they can be checked again:

```bash
# Skipped tests: single- and multi-line forms.
grep -rn 'cfg_attr(windows, ignore' crates
grep -rn -A2 'cfg_attr($' crates | grep -A1 'windows,'
# The "not available" answers.
grep -rn 'not available on Windows yet' crates
# Unix-only tests in the in-scope crates: #[cfg(unix)], #[cfg(not(windows))],
# #[cfg(target_os = "macos" | "linux")] on a #[test] fn, a test module, or a
# whole test file (#![cfg(...)]).
```

## Skipped tests (ignored on Windows)

65 rows. 35 of them are **Done** (the test now runs on Windows); the rest are
still ignored there. With the platform-specific ignores on every system, CI at
0ce6648b showed 212 ignored on Windows (before step 2).

| Test | Where | Reason (the `ignore` text) | Fixed by |
|---|---|---|---|
| `it_listens_in_a_private_directory_and_cleans_up` | `core-control/tests/server.rs:106` | reads Unix mode bits; the_control_folder_admits_only_this_user checks Windows | None: covered by its Windows twin |
| `dest_path_refuses_paths_not_in_normal_form` | `core-ffi/src/bounce.rs:1236` | spells Unix paths ('/', '/.', '//'); the Windows path forms are not covered yet | Tests (with approach B) |
| `the_music_folder_is_the_desktops_on_linux` | `core-ffi/src/media.rs:922` | the Linux desktop's XDG music folder, with Unix paths | None: covered by its Windows twin |
| `hostile_requests` | `core-ffi/tests/aaf.rs:515` | makes a FIFO with mkfifo and links to /dev/zero, which Windows lacks | Tests (with approach B): split the FIFO and `/dev/zero` cases out so the rest runs on Windows |
| `hostile_bounce_requests_are_refused` | `core-ffi/tests/bounce.rs:1076` | makes a read-only folder with Unix permission bits | Tests (with approach B): an ACL twin |
| `copy_that_is_a_fifo_or_link_is_refused` | `core-ffi/tests/co_producer_copies.rs:382` | makes FIFOs with mkfifo; Windows has no FIFOs | Tests (with approach B): split the FIFO case out so the rest runs on Windows |
| `hostile_requests` | `core-ffi/tests/dawproject.rs:915` | makes a FIFO with mkfifo and links to /dev/zero, which Windows lacks | Tests (with approach B): split the FIFO and `/dev/zero` cases out so the rest runs on Windows |
| `missing_and_undecodable_audio_become_offline` | `core-ffi/tests/dawproject.rs:1442` | makes a FIFO with mkfifo; Windows has no FIFOs | Tests (with approach B): split the FIFO case out so the rest runs on Windows |
| `import_hostile_requests` | `core-ffi/tests/dawproject.rs:1866` | makes a FIFO with mkfifo and links to /dev/zero, which Windows lacks | Tests (with approach B): split the FIFO and `/dev/zero` cases out so the rest runs on Windows |
| `hostile_requests` | `core-ffi/tests/dawproject_merge.rs:1085` | makes a FIFO with mkfifo and uses /dev/zero, which Windows lacks | Tests (with approach B): split the FIFO and `/dev/zero` cases out so the rest runs on Windows |
| `a_clap_editor_opens_only_on_the_main_thread` | `core-ffi/tests/editors.rs:79` | plug-in editor windows on Windows are not covered yet (the test plug-in offers no Win32 editor) | Done (Task 12): runs on Windows |
| the whole `editors_main` binary (`harness = false`) | `core-ffi/tests/editors_main.rs:21` | plug-in editor windows on Windows are not covered yet (the test plug-in offers no Win32 editor) | Done (Task 12): runs on Windows |
| `hostile_requests_are_refused` | `core-ffi/tests/for_daw.rs:743` | makes a FIFO with mkfifo and uses /dev/zero, which Windows lacks | Tests (with approach B): split the FIFO and `/dev/zero` cases out so the rest runs on Windows |
| `install_never_targets_the_real_library_in_tests` | `core-ffi/tests/install_multiq.rs:221` | the real Library is a macOS folder; Windows has no default (see below) | None: covered by its Windows twin |
| `loading_a_device_or_a_fifo_is_refused_at_once` | `core-ffi/tests/keys.rs:316` | makes a FIFO with mkfifo; Windows has no FIFOs | None: Windows has no FIFOs or device files |
| `non_regular_files_are_refused_promptly` | `core-ffi/tests/media_pool.rs:1045` | makes a FIFO with mkfifo; Windows has no FIFOs | None: Windows has no FIFOs or device files |
| `an_unreadable_recorded_folder_is_never_removed` | `core-ffi/tests/record.rs:2206` | makes an unreadable folder with Unix permission bits | Tests (with approach B): an ACL twin |
| `a_failed_save_at_stop_is_reported_and_keeps_the_take` | `core-ffi/tests/record.rs:3482` | makes a read-only package with Unix permission bits | Tests (with approach B): an ACL twin |
| `the_editor_opens_at_its_size_in_points_with_the_scale_set_before_the_parent` | `core-host/tests/clap_editor.rs:79` | needs a CLAP editor: the test editor embeds in Cocoa or X11 only, no Win32 editor yet | Done (Task 11): runs on Windows |
| `without_a_scale_the_editor_opens_at_scale_one_and_bad_scales_count_as_one` | `core-host/tests/clap_editor.rs:102` | needs a CLAP editor: the test editor embeds in Cocoa or X11 only, no Win32 editor yet | Done (Task 11): runs on Windows |
| `resize_takes_and_returns_points` | `core-host/tests/clap_editor.rs:127` | needs a CLAP editor: the test editor embeds in Cocoa or X11 only, no Win32 editor yet | Done (Task 11): runs on Windows |
| `a_new_scale_applies_at_the_next_open` | `core-host/tests/clap_editor.rs:148` | needs a CLAP editor: the test editor embeds in Cocoa or X11 only, no Win32 editor yet | Done (Task 11): runs on Windows |
| `a_resizable_editors_request_is_clamped_set_and_reported_once_in_points` | `core-host/tests/clap_editor.rs:174` | needs a CLAP editor: the test editor embeds in Cocoa or X11 only, no Win32 editor yet | Done (Task 11): runs on Windows |
| `a_fixed_editors_request_is_reported_as_asked_without_set_size` | `core-host/tests/clap_editor.rs:207` | needs a CLAP editor: the test editor embeds in Cocoa or X11 only, no Win32 editor yet | Done (Task 11): runs on Windows |
| `a_request_that_fails_at_idle_restores_the_windows_size` | `core-host/tests/clap_editor.rs:232` | needs a CLAP editor: the test editor embeds in Cocoa or X11 only, no Win32 editor yet | Done (Task 11): runs on Windows |
| `requests_without_an_open_editor_are_refused_or_dropped` | `core-host/tests/clap_editor.rs:256` | needs a CLAP editor: the test editor embeds in Cocoa or X11 only, no Win32 editor yet | Done (Task 11): runs on Windows |
| `unregister_calls_during_destroy_are_accepted` | `core-host/tests/clap_editor.rs:303` | needs a CLAP editor: the test editor embeds in Cocoa or X11 only, no Win32 editor yet | Done (Task 11): runs on Windows |
| `only_test_view_has_an_editor_and_asking_keeps_no_view_alive` | `core-host/tests/vst3_editor.rs:70` | needs a VST3 editor: no Windows (HWND) view embedding yet | Done (Task 11): runs on Windows |
| `a_view_that_supports_no_platform_type_is_no_editor` | `core-host/tests/vst3_editor.rs:90` | needs a VST3 editor: no Windows (HWND) view embedding yet | Done (Task 11): runs on Windows |
| `the_editor_opens_at_its_size_in_points_with_the_scale_before_attached_on_linux_and_windows` (was `…_on_linux_only`) | `core-host/tests/vst3_editor.rs:103` | needs a VST3 editor: no Windows (HWND) view embedding yet | Done (Task 11): runs on Windows |
| `without_a_scale_and_with_bad_scales_the_editor_opens_at_scale_one` | `core-host/tests/vst3_editor.rs:129` | needs a VST3 editor: no Windows (HWND) view embedding yet | Done (Task 11): runs on Windows |
| `resize_goes_through_check_size_constraint_and_on_size_in_points` | `core-host/tests/vst3_editor.rs:150` | needs a VST3 editor: no Windows (HWND) view embedding yet | Done (Task 11): runs on Windows |
| `a_fixed_size_view_keeps_its_size_and_gets_no_on_size_from_a_user_resize` | `core-host/tests/vst3_editor.rs:173` | needs a VST3 editor: no Windows (HWND) view embedding yet | Done (Task 11): runs on Windows |
| `a_resize_view_inside_attached_is_reported_at_the_next_idle_and_answered_with_on_size` | `core-host/tests/vst3_editor.rs:185` | needs a VST3 editor: no Windows (HWND) view embedding yet | Done (Task 11): runs on Windows |
| `a_resize_view_after_open_is_reported_and_the_latest_wins` | `core-host/tests/vst3_editor.rs:204` | needs a VST3 editor: no Windows (HWND) view embedding yet | Done (Task 11): runs on Windows |
| `a_resize_asked_before_close_is_not_reported_after_it` | `core-host/tests/vst3_editor.rs:224` | needs a VST3 editor: no Windows (HWND) view embedding yet | Done (Task 11): runs on Windows |
| `close_removes_clears_the_frame_and_releases_the_view_in_order_and_reopens` | `core-host/tests/vst3_editor.rs:237` | needs a VST3 editor: no Windows (HWND) view embedding yet | Done (Task 11): runs on Windows |
| `opening_an_open_editor_again_closes_the_first_view` | `core-host/tests/vst3_editor.rs:264` | needs a VST3 editor: no Windows (HWND) view embedding yet | Done (Task 11): runs on Windows |
| `a_failed_attached_leaves_no_view_and_no_frame` | `core-host/tests/vst3_editor.rs:279` | needs a VST3 editor: no Windows (HWND) view embedding yet | Done (Task 11): runs on Windows |
| `dropping_an_open_editor_releases_the_view_before_the_controller_terminates` | `core-host/tests/vst3_editor.rs:301` | needs a VST3 editor: no Windows (HWND) view embedding yet | Done (Task 11): runs on Windows |
| `a_new_scale_applies_at_the_next_open` | `core-host/tests/vst3_editor.rs:323` | needs a VST3 editor: no Windows (HWND) view embedding yet | Done (Task 11): runs on Windows |
| `sdk_again_has_an_editor_and_the_note_expression_synth_has_none` | `core-host/tests/vst3_editor.rs:353` | needs a VST3 editor: no Windows (HWND) view embedding yet | Done (Task 11): runs on Windows |
| `class_ids_are_32_upper_case_hex_digits` | `core-host/tests/vst3_scan.rs:96` | macOS/Linux byte layout; Windows: class_ids_are_spelled_as_the_sdk_spells_them | None: covered by its Windows twin |
| `search_paths_are_the_standard_vst3_folders` | `core-host/tests/vst3_scan.rs:310` | the macOS and Linux folders; Windows has windows_folders_follow_the_specs | None: covered by its Windows twin |
| `external_media` | `core-io/tests/dawproject_limits.rs:1296` | makes a FIFO with mkfifo; Windows has no FIFOs | Tests (with approach B): split the FIFO case out so the rest runs on Windows |
| `a_stale_partial_does_not_block_the_export` | `core-media/tests/export.rs:787` | Windows has no advisory locks here yet: a leftover partial is reported, never removed | Installer (release hardening): a lock on Windows, then clear the stale partial |
| `spans_take_the_first_free_number_and_clear_a_stale_partial` | `core-media/tests/export.rs:952` | Windows has no advisory locks here yet: a leftover partial is reported, never removed | Installer (release hardening): a lock on Windows, then clear the stale partial |
| `a_device_is_refused` | `core-media/tests/wav.rs:510` | Windows has no /dev/null device file | None: Windows has no FIFOs or device files |
| `a_fifo_is_refused_without_blocking` | `core-media/tests/wav.rs:516` | Windows has no FIFOs (the CI shell's mkfifo makes a plain file) | None: Windows has no FIFOs or device files |
| `launch_reports_an_app_that_exits_early` | `vizctl/tests/cli.rs:221` | launches Unix programs (/usr/bin/true, /bin/sleep) in /tmp; vizctl launch on Windows is not covered yet | Done |
| `dropping_launched_quits_with_discard` | `vizctl/tests/cli.rs:341` | launches Unix programs (/usr/bin/true, /bin/sleep) in /tmp; vizctl launch on Windows is not covered yet | Done |
| `dropping_launched_stops_the_child_unless_detached` | `vizctl/tests/cli.rs:372` | launches Unix programs (/usr/bin/true, /bin/sleep) in /tmp; vizctl launch on Windows is not covered yet | Done |
| `launch_refuses_a_home_whose_vizdaw_still_answers` | `vizctl/tests/cli.rs:428` | launches Unix programs (/usr/bin/true, /bin/sleep) in /tmp; vizctl launch on Windows is not covered yet | Done |
| `launch_refuses_a_home_others_could_have_planted` | `vizctl/tests/cli.rs:463` | launches Unix programs (/usr/bin/true, /bin/sleep) in /tmp; vizctl launch on Windows is not covered yet | Done |
| `the_support_folder_is_vizdaw_mcps` | `vizdaw-app/tests/co_producer_settings.rs:176` | macOS and Linux folders under HOME; Windows: tests/user_folders.rs | None: covered by its Windows twin |
| `external_commands_check_their_arguments` | `vizdaw-app/tests/external_commands.rs:163` | its real editor is a Unix shell script (a macOS .app); a Windows .exe editor is not covered yet | Done |
| `editor_app_refuses_what_is_not_an_application` | `vizdaw-app/tests/external_commands.rs:494` | its real editor is a Unix shell script (a macOS .app); a Windows .exe editor is not covered yet | Done |
| `the_live_opener_passes_one_argument_and_no_shell` | `vizdaw-app/tests/external_commands.rs:586` | runs a /bin/sh script as the editor; launching a Windows editor is not covered yet | Done |
| `a_late_open_failure_stays_on_its_document` | `vizdaw-app/tests/external_commands.rs:654` | runs a /bin/sh script as the editor; launching a Windows editor is not covered yet | Done |
| `a_folder_others_can_write_is_refused` | `vizdaw-mcp/src/app.rs:493` | Unix mode bits; on Windows the socket's folder is not the support folder (core-control tests the control folder) | None: covered by its Windows twin |
| `support_dir_follows_the_platform` | `vizdaw-mcp/src/lib.rs:1411` | macOS and Linux folders under HOME; Windows: tests/support_dir.rs | None: covered by its Windows twin |
| `screenshot_symlink_is_refused` | `vizdaw-mcp/src/lib.rs:1470` | makes a FIFO with mkfifo; Windows has no FIFOs | Tests (with approach B): split the FIFO case out so the rest runs on Windows |
| `a_flood_while_a_call_waits_stays_bounded` | `vizdaw-mcp/tests/server.rs:534` | reads the child's memory with ps -o rss; reading it on Windows is not covered yet | Tests (with approach B) |
| `it_will_not_start_without_an_absolute_home` | `vizdaw-mcp/tests/server.rs:578` | Windows has no HOME; see it_will_not_start_without_an_absolute_roaming_folder | None: covered by its Windows twin |
| `it_will_not_connect_in_a_folder_others_can_write` | `vizdaw-mcp/tests/server.rs:627` | Unix mode bits; on Windows the socket's folder is the control folder, which core-control's tests check | None: covered by its Windows twin |

## Unix-only tests (not compiled on Windows)

120 tests in 70 places in the in-scope crates. Most were Unix-only before
step 1; those with a Windows twin got it in Tasks 2 to 7.

| Test | Where | Tests | Reason | Fixed by |
|---|---|---|---|---|
| `the_co_producer_socket_lives_in_the_support_folder` | `core-control/tests/server.rs:589` | 1 | the Unix socket path; Windows keeps it in the local control folder | None: platform-specific; the Windows twin is `the_co_producer_socket_lives_in_a_private_local_folder` |
| `verify_dir_accepts_the_checked_private_directory` | `core-control/src/server.rs:989` | 1 | Unix mode bits and uid | None: platform-specific; the Windows twin is `verify_dir_refuses_another_or_an_open_directory_on_windows` |
| `verify_dir_refuses_a_directory_swapped_for_a_symlink` | `core-control/src/server.rs:999` | 1 | Unix symlink, mode bits and uid | Tests (with approach B): a link-swap twin (needs Developer Mode or the symlink privilege) |
| `verify_dir_refuses_a_directory_opened_to_others` | `core-control/src/server.rs:1021` | 1 | Unix mode bits | None: platform-specific; the Windows twin is `verify_dir_refuses_another_or_an_open_directory_on_windows` |
| `a_read_only_package_keeps_the_copies_in_the_stand_in` | `core-ffi/tests/notes.rs:419` | 1 | a read-only package by Unix mode bits | Tests (with approach B): an ACL twin |
| `support_and_music_folders_are_under_home` | `core-ffi/tests/user_folders.rs:10` | 1 | HOME and XDG folders | None: platform-specific; the Windows twin is `support_and_music_folders_are_known_folders` |
| the whole file | `core-ffi/tests/input_thread.rs:1` | 8 | live input on macOS and Linux (the offline device stands in) | Done (Task 10): compiled and run on Windows too |
| `an_au_editor_opens_only_on_the_main_thread` | `core-ffi/tests/editors.rs:102` | 1 | the macOS plug-in format | None: macOS or Linux only |
| the whole file | `core-ffi/tests/live_pipewire.rs:1` | 4 | Linux live audio | None: macOS or Linux only |
| the whole file | `core-ffi/tests/synth_sinks.rs:1` | 6 | the Built-in Synth off macOS, with a PipeWire runtime folder | Done (Task 10): runs on Windows, with the real font in the `windows` job's SoundFont tests step |
| `the_live_engine_uses_the_default_worker_count` | `core-ffi/tests/plugins.rs:259` | 1 | compiled on Windows since Task 10, and ignored there: "needs an audio output device; the lab PC runs it with --ignored" | Ignored on Windows because hosted CI has no audio device; the lab PC runs it with --ignored |
| `install_refuses_symlinks` | `core-ffi/tests/install_multiq.rs:116` | 1 | Unix symlinks into the install folder | Installer (release hardening): the Windows plug-in install folder belongs to the installer |
| `install_leaves_no_half_bundle` | `core-ffi/tests/install_multiq.rs:160` | 1 | a read-only folder by Unix mode bits; Windows has no install folder yet | Installer (release hardening): the Windows plug-in install folder belongs to the installer |
| `links_are_left` | `core-ffi/tests/orphaned_untitled.rs:376` | 1 | Unix symlinks | Tests (with approach B): a link twin (Developer Mode) |
| `a_hard_linked_recording_is_copied_not_moved` | `core-ffi/tests/orphaned_untitled.rs:407` | 1 | Unix hard links and inode numbers | Tests (with approach B): a hard-link twin (core_fsafe::file_id and link_count work on Windows) |
| `a_refused_claim_moves_nothing_and_is_told` | `core-ffi/tests/orphaned_untitled.rs:452` | 1 | a read-only folder by Unix mode bits | Tests (with approach B): an ACL twin |
| `recordings_that_cannot_leave_their_folder_are_told_and_not_copied` | `core-ffi/tests/orphaned_untitled.rs:479` | 1 | Unix mode bits and hard links | Tests (with approach B): an ACL twin |
| `a_recording_that_cannot_be_read_is_told` | `core-ffi/tests/orphaned_untitled.rs:514` | 1 | an unreadable file by Unix mode bits | Tests (with approach B): an ACL twin |
| the whole file | `core-ffi/tests/trash_xdg.rs:1` | 12 | the XDG Trash | None: platform-specific; the Windows twin is platform-windows `trash.rs` (Recycle Bin) |
| `a_refused_microphone_is_why_record_refuses` | `core-ffi/tests/record.rs:712` | 1 | the microphone prompt of a live input | Done (Task 10): runs on Windows (the fake denial through Windows' permission) |
| `a_scratch_package_that_stays_after_a_clean_save_as_is_marked` | `core-ffi/tests/record.rs:1345` | 1 | a read-only folder by Unix mode bits | Tests (with approach B): an ACL twin |
| `a_take_save_as_could_not_read_keeps_the_scratch_package` | `core-ffi/tests/record.rs:1375` | 1 | Unix mode bits and symlinks | Tests (with approach B): an ACL twin |
| `a_save_as_into_a_folder_it_cannot_read_works` | `core-ffi/tests/record.rs:1503` | 1 | a write-only folder by Unix mode bits (and Windows skips the folder sync anyway) | Tests (with approach B): an ACL twin |
| `a_take_that_cannot_be_read_is_linked_and_not_copied` | `core-ffi/tests/record.rs:1585` | 1 | an unreadable file by Unix mode bits | Tests (with approach B): an ACL twin |
| `params_list_a_running_plugin` | `core-ffi/tests/mixer_chores.rs:655` | 1 | a macOS system plug-in | None: macOS or Linux only |
| `mod tests` | `core-ffi/src/host.rs:4359` | 7 | the live host on macOS and Linux | Done (Task 10): runs on Windows (none opens a device, so none is ignored); `a_windows_live_host_without_a_device_says_why` replaces the old "audio is not available" test |
| `the_clock_is_the_audio_clock` | `core-ffi/src/clock.rs:47` | 1 | the Linux audio clock | Done (Task 10): the Windows twin is `the_clock_is_the_qpc_clock` |
| `a_copy_goes_when_its_source_cannot` | `core-ffi/src/rescue.rs:553` | 1 | Unix mode bits | Tests (with approach B): an ACL twin |
| `only_this_users_folders_count` | `core-ffi/src/rescue.rs:619` | 1 | Unix uid | None: platform-specific; the Windows twin is `windows_counts_names_and_owners` |
| `a_package_that_cannot_be_made_is_an_error` | `core-ffi/src/media.rs:1003` | 1 | compiled for Unix only, though nothing in it is Unix-specific | Tests (with approach B): run it on Windows too |
| `a_link_keeps_the_package` | `core-ffi/src/media.rs:1118` | 1 | Unix symlinks | Tests (with approach B): a link twin (Developer Mode) |
| `delete_skips_open_songs_and_symlinks` | `core-ffi/src/stand_ins.rs:159` | 1 | Unix symlinks | Tests (with approach B): a link twin (Developer Mode) |
| `hostile_entries_are_skipped` | `core-ffi/src/stand_ins.rs:178` | 1 | FIFOs and Unix symlinks | Tests (with approach B): split the link cases out |
| `a_linked_untitled_folder_is_refused` | `core-ffi/src/stand_ins.rs:203` | 1 | Unix symlinks | Tests (with approach B): a link twin (Developer Mode) |
| `mod tests` | `core-ffi/src/editor.rs:176` | 2 | the Unix run loop under the editors | None: the Unix fd run loop; Windows has timers only, tested by `a_clap_timer_fires_from_run_loop_pump` |
| `verify_private_dir_refuses_a_world_readable_dir` | `core-fsafe/tests/fsafe.rs:196` | 1 | Unix mode bits | None: platform-specific; the Windows twin is `verify_private_dir_refuses_an_extra_ace` |
| the whole file | `core-host/tests/run_loop.rs:1` | 9 | the Unix fd run loop the editors use | None: the Unix fd run loop; Windows has timers only, tested by `a_clap_timer_fires_from_run_loop_pump` |
| the whole file | `core-host/tests/clap_gui_linux.rs:1` | 2 | Linux editors (X11) | None: macOS or Linux only |
| `a_mac_bundle_runs_contents_macos_named_by_its_plist` | `core-host/tests/vst3_scan.rs:128` | 1 | the macOS bundle layout | None: macOS or Linux only |
| `a_mac_bundle_executable_is_read_from_binary_and_escaped_plists` | `core-host/tests/vst3_scan.rs:166` | 1 | the macOS bundle layout | None: macOS or Linux only |
| `renamed_bundles_with_binary_plists_still_load` | `core-host/tests/vst3_scan.rs:195` | 1 | the macOS bundle layout | None: macOS or Linux only |
| `a_linux_bundle_runs_the_so_of_this_architecture` | `core-host/tests/vst3_scan.rs:209` | 1 | the Linux bundle layout | Tests (with approach B): a Windows bundle twin (the scan follows the Windows layout already) |
| `on_macos_the_frame_offers_no_run_loop` | `core-host/tests/vst3_editor.rs:336` | 1 | the macOS editor frame | None: macOS or Linux only |
| `mod linux` | `core-host/tests/vst3_editor.rs:370` | 3 | Linux editors (X11) | None: macOS or Linux only |
| `the_default_catalog_path_is_under_home` | `core-host/tests/catalog_path.rs:10` | 1 | HOME | None: platform-specific; the Windows twin is `the_default_catalog_path_is_under_local_app_data` |
| `on_macos_resize_requests_are_accepted_and_reported_in_points` | `core-host/tests/clap_editor.rs:286` | 1 | the macOS editor | None: macOS or Linux only |
| the whole file | `core-host/tests/vst3_gui_linux.rs:1` | 3 | Linux editors (X11) | None: macOS or Linux only |
| `ready_descriptors_get_the_events_they_asked_for` | `core-host/src/run_loop.rs:561` | 1 | the Unix fd run loop the editors use | None: the Unix fd run loop; Windows has timers only, tested by `a_clap_timer_fires_from_run_loop_pump` |
| `poll_results_map_to_clap_flags` | `core-host/src/run_loop.rs:585` | 1 | the Unix fd run loop the editors use | None: the Unix fd run loop; Windows has timers only, tested by `a_clap_timer_fires_from_run_loop_pump` |
| `a_descriptor_found_closed_is_told_once` | `core-host/src/run_loop.rs:602` | 1 | the Unix fd run loop the editors use | None: the Unix fd run loop; Windows has timers only, tested by `a_clap_timer_fires_from_run_loop_pump` |
| `mod tests` | `core-host/src/scan.rs:500` | 4 | the scan helper is run with `sh` (a Unix shell) | Tests (with approach B): a Windows helper twin |
| `mod run_loop_side` | `core-host/src/vst3/editor.rs:702` | 2 | the Unix fd run loop the VST3 editors use | None: the Unix fd run loop; Windows has timers only, tested by `a_clap_timer_fires_from_run_loop_pump` |
| `symlink_destinations` | `core-io/tests/base.rs:355` | 1 | Unix symlinks | Tests (with approach B): a link twin (Developer Mode) |
| `links_are_not_followed` | `core-io/tests/stems_folder.rs:297` | 1 | Unix symlinks | Tests (with approach B): a link twin (Developer Mode) |
| `a_fifo_is_not_a_regular_file` | `core-io/tests/stems_folder.rs:322` | 1 | a FIFO | None: Windows has no FIFOs |
| `a_name_that_is_not_utf8_does_not_panic` | `core-io/tests/stems_folder.rs:339` | 1 | a non-UTF-8 name from Unix bytes | Tests (with approach B): an unpaired-surrogate twin |
| `a_held_partial_refuses` | `core-media/tests/export.rs:830` | 1 | an advisory lock and a symlink | Installer (release hardening): with the lock on Windows |
| `a_span_into_a_folder_that_cannot_be_searched_says_why` | `core-media/tests/export.rs:1093` | 1 | Unix mode bits | Tests (with approach B): an ACL twin |
| `gpui_x11_editor_embeds_under_the_plugin_window` | `vizctl/tests/e2e_gpui.rs:5583` | 1 | the Linux interface (X11) | None: macOS or Linux only |
| `gpui_x11_vst3_view_embeds_under_the_plugin_window` | `vizctl/tests/e2e_gpui.rs:6164` | 1 | the Linux interface (X11) | None: macOS or Linux only |
| `gpui_x11_sdk_again_embeds_under_the_plugin_window` | `vizctl/tests/e2e_gpui.rs:6182` | 1 | the Linux interface (X11) | None: macOS or Linux only |
| `gpui_live_plays_records_and_lists_devices` | `vizctl/tests/e2e_gpui.rs:11412` | 1 | Linux live audio | None: macOS or Linux only |
| `gpui_live_survives_the_daemon_going` | `vizctl/tests/e2e_gpui.rs:11496` | 1 | Linux live audio | None: macOS or Linux only |
| `gpui_starts_without_pipewire` | `vizctl/tests/e2e_gpui.rs:11597` | 1 | Linux live audio | None: macOS or Linux only |
| `a_fresh_home_never_reuses_a_planted_directory` | `vizctl/src/launch.rs:524` | 1 | /tmp, Unix mode bits | None: platform-specific; the Windows twin is `a_fresh_home_never_reuses_a_planted_directory_on_windows` |
| `a_fresh_home_is_in_tmp_and_private` | `vizctl/src/launch.rs:544` | 1 | /tmp, Unix mode bits | None: platform-specific; the Windows twin is `a_fresh_home_is_in_temp_and_private` |
| `the_preferences_file_is_under_home` | `vizdaw-app/tests/user_folders.rs:8` | 1 | HOME | None: platform-specific; the Windows twin is `preferences_and_co_producer_folder_are_roaming` |
| `the_empty_midi_list_keeps_its_words_where_there_is_midi` | `vizdaw-app/src/lane_inputs.rs:1004` | 1 | Windows has no MIDI yet | Done (Task 10): runs on Windows; `the_empty_midi_list_says_midi_is_not_available_on_windows` is gone |
| `trailing_slash_path_is_refused` | `vizdaw-mcp/src/lib.rs:1554` | 1 | Unix paths, symlinks and uid | None: platform-specific; the Windows twin is in the same file |
| `foreign_owned_support_folder_is_refused` | `vizdaw-mcp/src/app.rs:458` | 1 | Unix uid | None: platform-specific; the Windows twin is in the same file |

## Not available on Windows yet

| Item | Where | What Windows answers | Fixed by |
|---|---|---|---|
| Live audio | `core-ffi/src/host.rs` (`AUDIO_NOT_ON_WINDOWS`), `platform-windows/src/lib.rs` | "audio is not available on Windows yet"; a live host refuses with "…; set VIZDAW_AUDIO=offline". The device pickers show it. | Audio/MIDI: platform-windows has it (`hal`, `wasapi::backend`; tests `wasapi_hosted`, and `wasapi_live` on the lab PC); Done (Task 10): core-ffi's live host uses it; without a device the host says why (`hal::unavailable`) and "…; set VIZDAW_AUDIO=offline". Test: `a_windows_live_host_without_a_device_says_why` |
| MIDI in and out | `core-ffi/src/host.rs` (`MIDI_NOT_ON_WINDOWS`), `core-ffi/src/input.rs`, `vizdaw-app/src/lane_inputs.rs` | "MIDI is not available on Windows yet", in the MIDI pickers and the empty MIDI list. `vizdaw-app` reads `midi_unavailable()` every frame in `add_surface` (cheap; cache it then). | Audio/MIDI: platform-windows has it (`midi`, `winmm`; tests `winmm_hosted`, `midi_send_rt` and the `winmm` unit tests); input is stamped on the QPC clock when the listener thread reads it (`CALLBACK_THREAD` carries no WinMM timestamp, and the message time is tick-grade, ~15.6 ms); Done (Task 10): core-ffi lists, plays and records through it, and `midi_unavailable()` answers `None` |
| MIDI devices unplugged and plugged back in | `platform-windows/src/midi.rs` | A destination unplugged and plugged back in is not reopened until MIDI restarts (its sends are dropped and counted meanwhile); an input returns only if a reconnect runs while the device is absent (or WinMM closes its handle). Checked on the lab PC (W6). | A later Windows MIDI slice: WinMM gives no plug-in notice for a closed handle, so reopening needs a periodic list check (or Windows MIDI Services). Not done in step 2: no data is lost, and the sends are counted |
| Virtual MIDI ports (VizDAW's own source, "VizDAW Out") and live MIDI 2.0 | `platform-windows/src/midi.rs` (`VIRTUAL_NOT_ON_WINDOWS`) | Not available on Windows yet. `open_virtual_source` and the test-only `connect_own_only` answer "virtual MIDI ports are not available on Windows yet": WinMM has no virtual ports. Live MIDI 2.0 is absent: WinMM carries MIDI 1.0 only. Test: `the_lists_answer_and_the_virtual_source_says_why`. | Windows MIDI Services, with the MIDI-CI work |
| Installing the bundled EQ as a system plug-in | `core-ffi/src/bundled.rs` | "installing an AU is not available on Windows yet". The Windows plug-in format (VST3 or CLAP) and its install folder come with the installer. Test: `install_without_a_folder_is_unavailable_on_windows`. | Installer |
| Plug-in editor windows | `core-host` (CLAP, VST3 editors), `core-ffi/src/editor.rs`, `vizdaw-gpui/src/plugin_windows/windows.rs`, `platform-windows/src/window.rs` | Was: the VST3 editor answered "the editor does not embed in this platform's windows"; CLAP had no Win32 editor. An editor opened on a thread not marked as the main thread is refused with a message (no debug assertion), and `vizdaw-gpui`'s `run()` marks the main thread first thing (Done in Task 2). | Done. Task 11: core-host embeds VST3 `HWND` views and CLAP `win32` GUIs (the `clap_editor.rs` and `vst3_editor.rs` tests above run on Windows). Task 12: the app makes a Win32 container child window under the plug-in window's header (`platform_windows::window`, test `a_container_lives_under_its_parent_and_goes`), and the test plug-in's real Win32 editors draw under a parent (`core-host/tests/gui_windows.rs`: `the_clap_gui_kind_draws_a_child_window_under_the_parent`, `the_vst3_gui_view_draws_a_child_window_under_the_parent`); `editors.rs` and `editors_main` run on Windows |

## Known limits and deferred review minors

From the Task 1 to 12 reviews. None is a crash, data loss or a wrong
overwrite on Mac or Linux; each says what Windows does today.

| Item | Kind | Why it is left | Fixed by |
|---|---|---|---|
| A Windows save skips the folder sync, and its rename is not write-through | Known limit (durability) | Was: `write_atomic`'s folder sync is Unix-only, and on Windows the file's own data was flushed, then renamed with `std::fs::rename`; after a power cut the rename itself could be lost (the older file stays, never a torn one). Now every replacing temp-then-rename that relied on a folder sync moves with `core_fsafe::rename_replace` on Windows: `MoveFileExW` with `MOVEFILE_REPLACE_EXISTING \| MOVEFILE_WRITE_THROUGH`, verbatim paths; when that is refused (access denied or a sharing violation, such as a destination another program holds open with delete sharing) it falls back to `std::fs::rename`, as before, which is not write-through. Sites: `core_model::file::write_atomic` (project saves, autosaves), `core_media::import::rename_replace` (used by `core_media::export::PendingExport::commit`, `core_media::overview::Overview::write`, `core_io::write::PendingFile::commit` and core-ffi's Save As `copy_media`). The never-replacing moves were already write-through (`core_fsafe::rename_noreplace`); core-ffi's `durable::rename_new` now calls it instead of its own copy. Mac and Linux are unchanged. A test cannot show the move survives a power cut: that stays a lab check. | Done. Tests (Windows): `rename_replace_replaces_and_a_missing_source_is_not_found`, `rename_replace_falls_back_when_another_program_holds_the_file` (`core-fsafe/tests/fsafe.rs`), `a_windows_save_replaces_the_file_through_the_write_through_move` (`core-model/tests/file.rs`), `a_windows_replacing_export_commit_uses_the_write_through_move` (`core-media/tests/export.rs`), `a_windows_rewrite_replaces_through_the_write_through_move` (`core-media/src/overview.rs`), `a_windows_replacing_commit_uses_the_write_through_move` (`core-io/tests/base.rs`), `a_windows_save_as_replaces_other_audio_through_the_write_through_move` (`core-ffi/src/media.rs`) |
| vizctl and vizdaw-mcp require fully private folders on Windows | Known limit (stricter than Unix) | Accepted in Task 3: their folders are made private when created, so only a folder changed by hand is refused. | None (by design) |
| The Co-Producer settings folder: links refused, its ACL rewritten on every call | Known limit | `make_private` on Windows refuses a linked folder (Unix follows) and sets the ACL each time, which is idempotent. | Installer (release hardening) |
| `make_private_dir` sets the DACL before the owner | Known limit | If the owner step fails, the folder is already private to this user (the safe side). | Installer (release hardening) |
| A failed `SetSecurityInfo` after create leaves the object | Known limit | It is still private from its creation descriptor. Say so in `core-fsafe/src/lib.rs`. | Installer (release hardening) |
| The metrics folder check compares with the current user, not the folder's owner, and reads the path after the link check | Known limit | Same answer for a folder this user made; a window between the two reads. | Installer (release hardening) |
| `rename_new` maps a missing source to the OS error | Known limit | As ruled in Task 3; the message names the OS error, not ours. | None (ruled) |
| `rename_new` and `package_relative` are `pub` for tests | Cleanup | Mark them `#[doc(hidden)]`. | Tests (with approach B) |
| The metrics temp file is opened read and write on Unix | Cleanup (Unix) | Harmless. | None |
| The control channel's identity checks on Windows | Known limit (control channel) | `core-control` has no `unsafe`, so it cannot check the socket file's AF_UNIX reparse tag itself (`core_fsafe::is_af_unix_socket` does it before a remove); the listener cannot be proved to be the file; the socket file inherits its folder's ACL (the control folder is private); there is no peer check (`PeerHook` is `None`). Only this user can reach the private control folder. | Installer (release hardening) |
| The Co-Producer approval sheet always asks on Windows; Always Allow is refused with a message | Known limit | The peer's program path cannot be checked without a peer check. | Installer (release hardening) |
| vizdaw-mcp makes the control folder as a side effect on Windows, and works its path out twice per connect | Known limit | Harmless: the folder is made private, and the same way as the app makes it. | Installer (release hardening) |
| The test helper `isolate_local_app_data` leaves `%TEMP%\vizdaw-test-local-<pid>`, and relies on the `FakeSink` being made first | Test cleanup | Small leftovers on the test machine only. | Tests (with approach B) |
| A `vizdaw-mcp` `server.rs` Windows test leaves `VIZDAW_LOCAL_APP_DATA` pointing at a deleted temp folder | Test cleanup | Only later tests in the same process could see it; none reads it. | Tests (with approach B) |
| `VIZDAW_LOCAL_APP_DATA` also moves the user CLAP folder | Docs | Intended for test isolation; document it beside the variable. | Tests (with approach B) |
| `CLAP_PATH` is read on Windows only | Known limit (Mac, Linux) | The Windows plug-in folders follow the CLAP spec, which names `CLAP_PATH`; macOS and Linux keep today's folders. | None (Mac and Linux unchanged by step 1) |
| `clap_host`'s "no POSIX fd" assertion is vacuous on Windows | Test gap | **Done in Task 11**: the timer kind asks the host for `clap.posix-fd-support` by its id (`PARAM_HOST_EXTENSION`) and gets null, while `clap.timer-support` is there. Test `windows_hosts_offer_no_posix_fd_extension`. | Done |
| `windows_arch_dir` is written twice (`core-host` and `test-plugins`) | Cleanup | Add cross-reference comments, or share it. | Tests (with approach B) |
| A file-wide `allow(clippy::unnecessary_cast)` on Windows in the VST3 `ffi.rs` and `processor.rs` | Cleanup | Narrow it to the constants that need it. | Tests (with approach B) |
| Windows tests leave plug-in DLL temp folders | Test cleanup | A loaded DLL is never unloaded, so its folder can't be removed while the test runs. | Tests (with approach B) |
| Song notes open through `explorer.exe`; success means it launched | Known limit | **Done in Task 3**: `platform_windows::open::open_with_default` (`ShellExecuteExW`, verb `open`) answers a missing file as `NotFound` and a kind no app opens as `Unsupported`; the notes opener uses it. Test `opening_a_missing_note_says_not_found`. | Done |
| `support_dir` and `scratch_parent` panic on Windows when a Known Folder is missing | Known limit | **Done in Task 2**: `run()` checks the local, roaming and Music folders at startup, names the missing one and exits with status 2 (test `a_missing_known_folder_is_named_not_panicked`). | Done |
| `vizdaw-gpui`'s `live.rs` falls back to the local support folder when the roaming lookup fails, where vizdaw-mcp errors | Known limit | **Done in Task 2**: the app no longer starts without the roaming folder, so the two cannot disagree. | Done |
| The plug-in catalog is per machine (`%LOCALAPPDATA%\VizDAW`), not roaming | Known limit (by design) | Large and machine-specific; a roaming profile rescans on each machine. | None (ruled) |
| vizdaw-play's "no plugin catalog folder" error path is untested | Test gap | Needs a missing Known Folder. | Tests (with approach B) |
| No `WrongOwner` test on Windows | Test gap | It needs a second user account; the lab PC can have one. | Tests (with approach B) |
| `process_exists` and PID reuse | Known limit | A reused PID reads as alive, so a stale claim is kept (the safe direction), never taken. | None (safe) |
| vizctl's end-to-end checks of folder modes are Unix-only | Test gap | The Windows ACL checks are in `core-fsafe` and `vizctl`'s unit twins. | Tests (with approach B) |
| `other_exception` counts `exit(-1)` and `CONTROL_C_EXIT` as a crash | Known limit | A scan helper that exits that way is reported as crashed. | Installer (release hardening) |
| `free_bytes`: the doc says "file"; a UNC root needs a trailing `\` | Known limit | Free space on a UNC share may read as unknown. | Installer (release hardening) |
| AAF `url_path` doesn't handle UNC or `\\?\` paths | Known limit | Such media is exported with a path other readers may not open. | Installer (release hardening) |
| A refused symlink returns early and skips unrelated later checks (metrics, notes, `core-control` Co-Producer) | Known limit | The link is refused either way; only the later message is missed. | Installer (release hardening) |
| The rescue claim is skipped when another process holds the owner file (for example an antivirus scan) | Known limit | It is retried later, not lost. | None (safe) |
| The cleaners don't handle reserved names (`CON`, `NUL`, …) or trailing dots and spaces | Done | `core_fsafe::windows_safe_name` maps them (`NUL.wav` is `NUL-.wav`; a trailing dot or space becomes `-`), and every cleaner that builds a final file or folder name from user text calls it on Windows (bounce stems, recorded takes, imports, edit copies, interchange clips). Tests: `reserved_names_and_trailing_dots_are_mapped` (`core-fsafe/tests/names.rs`), `a_song_named_nul_bounces_to_a_real_file` (`core-ffi/tests/bounce.rs`), `a_project_that_refers_to_nul_wav_opens_with_that_media_offline` (`core-ffi/tests/media_offline.rs`). | None |
| Four raw Windows file calls don't use the long-path form | Known limit | The two exclusive renames (which duplicate each other), `free_bytes` and the Recycle Bin call pass paths without the `\\?\` form, so past 260 characters they fail with an error; nothing is lost. | Installer (release hardening) |
| vizdaw-play live playback says "live playback is not available on this platform" | Not available on Windows yet | Done (Task 10): it now plays on Windows (WASAPI, WinMM; Ctrl+C and Ctrl+Break stop it), and `--list` names the MIDI sources after the destinations. Other systems keep the old text. | Done |
| vizctl's fresh-home creation on Windows reuses a same-user private folder that appears between check and create | Known limit | Unix refuses; the names carry the pid and nanoseconds, so the race is negligible. | Installer (release hardening) |
| A Windows stop may cut a reply still being written after the 500 ms grace | Known limit | The client sees a closed connection, as after a crash. | Installer (release hardening) |
| `clip_name` doesn't map control characters | Known limit | The write fails with an error; it never escapes the folder. | Installer (release hardening) |
| Test helpers (`test_symlink`, `native`, `sleeper`) are copied per crate | Cleanup | Ruled in Task 7: the plan put them in each crate's test support. | Tests (with approach B) |
| The `Win32_UI_Shell` feature in `core-fsafe` was unused (Task 2) | Cleanup | **Done**: `core-fsafe` now uses it for the Known Folders (`SHGetKnownFolderPath`). | Done |
| The Windows arm of `Stamp` (modified time from metadata) was untested | Test gap | **Done in Task 8**: `a_stamp_changes_with_the_modified_time` runs on every platform. | Done |
| The path-slash test was only meaningful on a Windows run | Test gap | **Done**: the gating Windows job runs it. | Done |
| The CI test step was inside a `continue-on-error` job | CI | **Done in Task 8**: the job gates. | Done |
| `ui.screenshot` says "Screenshots are not available on Windows yet." | Not available on Windows yet | Capturing the window needs a read of the DirectX swap chain. The answer is in `vizdaw-gpui/src/screenshot.rs`. | A later Windows UI slice (backlog row "Windows screenshots") |
| `quit_answers_a_waiting_caller_over_a_real_socket` (`vizdaw-gpui/tests/co_producer_sheet.rs`) is `cfg(unix)` | Test gap | It connects with a Unix-domain `UnixStream`; the Co-Producer channel on Windows has no test client yet. | Installer (release hardening): with the peer check, which the same channel needs first |
| `reload_external_answers_when_its_import_ends` (`vizdaw-gpui/tests/control.rs`) is ignored on Windows | Test gap | `region.open_external`'s `app` parameter must end in `.app` (core-control schema), so an `.exe` editor is refused there although `editor_app` accepts one. | A later slice: the schema's `app` rule (it is the external sample editor, not the plug-in editors, which are Done) |
| `every_kind_of_crash_gives_its_signal` (`vizdaw-scan/tests/scan.rs`) is ignored on Windows | Test gap | The crash handler (signals) is unix-only; on Windows the parent reads the exit NTSTATUS (`core-host/src/scan.rs`), which has its own tests. | None: covered by its Windows twin (the NTSTATUS tests) |
| `the_switch_starts_a_real_server` (`vizdaw-gpui/tests/co_producer_channel.rs`) is ignored on Windows | Test gap | The Windows control server refuses a temp folder "open to other users"; the test needs a folder with a private ACL. | Tests (with approach B): an ACL-private temp folder for the test |
| The Co-Producer approvals live in memory on Windows (`approval_store`) | Not available on Windows yet | There is no Credential Manager store yet, so approvals are lost at quit. | Installer (release hardening): the Credential Manager store belongs with Always Allow, which needs the peer check |
| The download has no icon, and is unsigned | Known limit | The build embeds an icon only when `VIZDAW_WINDOWS_ICON` names an `.ico` at build time (the file is never in the repository), so the CI download shows Windows' default icon; and Windows may warn about an unsigned program. Checked on the lab PC with an icon built in (W11). | Installer (release hardening); backlog row "A brand `.ico` in the release build" |
| A failure to open the microphone (privacy switch off, no input device) stops the output too | Known limit | The capture side is opened with the output, and a refusal there fails the whole stream, so a song with no recording still can't play until the input is turned off in Settings › Audio. The refusal shows the privacy message. Checked on the lab PC (W4). | A later Windows audio slice: open the output alone, and the input when a track asks |
| Two devices on different clocks (input and output) drift and produce an XRUN now and then | Known limit | The capture FIFO and the render period run on two device clocks; without drift correction a slow drift empties or fills the FIFO and shows one XRUN in Faults every so often. A single device is not affected. Checked on the lab PC (W12 and W2). | A later Windows audio slice (drift correction) |
| A stream may show one XRUN at its start | Known limit | With a large low-latency buffer the first period may be late. Checked on the lab PC (W12). | A later Windows audio slice, if the lab PC shows it |
| A System Exclusive send holds the other MIDI outputs while it goes | Known limit | One send is polled to the end while the outputs lock is held, so a long SysEx delays notes to the other destinations by its transmit time. Rare in songs; the lab PC can time it with a synth (W9). | A later Windows MIDI slice: poll the buffer across ticks |
| Recorded MIDI is stamped when VizDAW reads it, not when the device sent it | Known limit | WinMM gives no per-message timestamp with the callback VizDAW uses, and the message time it does give is tick-grade (about 15.6 ms). The stamp uses the performance counter on receipt, so it is as even as the listener thread (a few ms at worst). Checked on the lab PC (W5). | A later Windows MIDI slice (Windows MIDI Services timestamps) |
| A plug-in editor above the app's content, and the resizable toggle, are checked only by eye | Test gap | The container is a child window of a window that GPUI draws through DirectComposition, and `set_resizable` toggles the frame style; CI has no display to see either. Lab PC checks W13 and W14. | Tests (with approach B): none can be automated without a Windows screenshot (see "Windows screenshots") |
| The device-bound tests are ignored or skipped on hosted CI | Test gap | `the_live_engine_uses_the_default_worker_count` is ignored on Windows because hosted CI has no audio device; the lab PC runs it with --ignored, and `wasapi_live` skips without `VIZDAW_LIVE_WASAPI=1`. The lab PC runs both (runbook, "The lab-only tests"). | None: lab PC |

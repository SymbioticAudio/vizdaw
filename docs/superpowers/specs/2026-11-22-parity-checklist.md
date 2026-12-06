# Parity checklist for 27.1.0

Every later slice ticks rows in this list. Per the cross-platform design
(`2026-11-20-cross-platform-27-1-design.md`, section 10), a feature is done
when its row passes on the GPUI app. The baseline is the Swift app at the git
tag `swift-parity-baseline`; each row names something that app does.

How to read it: the **Mac** and **Linux** columns are blank until the row
passes on that platform in the GPUI app; "S1" means slice 1 did it. A row that
cannot pass on Linux at 27.1.0 is listed under "Linux gaps" with its answer.
Row IDs are registry command IDs, window kinds, and sheet or dialog titles.

Command rows are generated: `cargo run -p core-control --example dump_commands`
(245 commands). The "Menu item" column says whether the command has a menu
item (false: keys, the Keys settings and the control channel only). The Swift
app had neither `file.import_stems` nor `track.set_instrument`: they are new in
27.1.

## Commands

### File

| ID | Menu | Title | Shortcut | Menu item | Mac | Linux |
|---|---|---|---|---|---|---|
| file.new | File | New | ⌘N | true | S1 | S1 |
| file.open | File | Open… | ⌘O | true | S1 | S1 |
| file.create_demo | File | Create Demo Project |  | true | S1 | S1 |
| file.create_demo_audio | File | Create Demo Project with Audio |  | true | S7 | S7 |
| media.import | File | Import Audio… | ⇧⌘I | true | S7 | S7 |
| file.close | File | Close | ⌘W | true | S1 | S1 |
| file.save | File | Save | ⌘S | true | S1 | S1 |
| file.save_as | File | Save As… | ⇧⌘S | true | S1 | S1 |
| file.project_settings | File | Project Settings… |  | true | S7 | S7 |
| file.bounce | File | Bounce… |  | true | S7 | S7 |
| file.import_midi | File | Import MIDI File… |  | true | S7 | S7 |
| file.export_midi | File | MIDI File… |  | true | S7 | S7 |
| file.export_midi_clip | File | MIDI Clip File… |  | true | S7 | S7 |
| file.export_for_daw | File | For Another DAW… |  | true | S7 | S7 |
| file.import_dawproject | File | DAWproject… |  | true | S7 | S7 |
| file.export_dawproject | File | DAWproject… |  | true | S7 | S7 |
| file.import_aaf | File | AAF… |  | true | S7 | S7 |
| file.import_stems | File | Import Stems Folder… |  | true | Stems import (`stems` and `control_files` tests, `gpui_imports_a_stems_folder`, `gpui_refuses_a_stems_folder_it_cannot_import`; on screen: M43) | Stems import (CI run 47108797705; on screen: L50) |
| file.export_aaf | File | AAF… |  | true | S7 | S7 |
| file.interchange_report | File | Last Import or Export Report… |  | true | S7 | S7 |
| media.convert | File | Convert Media to Project Format |  | false | S7 | S7 |
| media.relink | File | Relink Media… |  | true | S7 | S7 |
| file.open_copy | File | Open Co-Producer Copy… |  | true | S7 | S7 |

### Edit

| ID | Menu | Title | Shortcut | Menu item | Mac | Linux |
|---|---|---|---|---|---|---|
| edit.undo | Edit | Undo | ⌘Z | true | S2 | S2 |
| edit.redo | Edit | Redo | ⇧⌘Z | true | S2 | S2 |

### View

| ID | Menu | Title | Shortcut | Menu item | Mac | Linux |
|---|---|---|---|---|---|---|
| ui.view_arrange | View | Arrange View | ⌃1 | true | S6a | S6a (no key: Linux key scheme pending) |
| ui.view_mix | View | Mix View | ⌃2 | true | S6a | S6a (no key: Linux key scheme pending) |
| ui.toggle_left | View | Left Pane | ⌃⌘← | true | S6a | S6a |
| ui.toggle_bottom | View | Bottom Pane | ⌃⌘↓ | true | S4 | S4 |
| ui.toggle_right | View | Right Pane | ⌃⌘→ | true | S6a | S6a |
| ui.pane | View | Set Pane |  | false | S6a | S6a |
| ui.theme | View | Theme |  | false | S9b | S9b |
| ui.set_transport_bar | View | Set Transport Bar |  | false | S3 | S3 |
| ui.reset_transport_bar | View | Reset Transport Bar |  | false | S3 | S3 |
| ui.customize_transport | View | Customize Transport Bar… |  | true | S9c | S9c |

### Editors

| ID | Menu | Title | Shortcut | Menu item | Mac | Linux |
|---|---|---|---|---|---|---|
| editors.piano_roll | Editors | Piano Roll | ⌘1 | true | S5 | S5 |
| editors.list | Editors | List | ⌘2 | true | S4; S88: with no track selected, ⌘2 shows the whole sequence (`gpui_the_list_edits_inserts_and_deletes`, `gpui_blocks_select_and_open_in_the_list`; on screen: M52); the List's Insert ▾ offers tempo, meter and marker rows on any target, a deliberate change from Swift (owner, 2026-12-03) | S4 |
| editors.strip_chart | Editors | Strip Chart | ⌘3 | true | S10c (`gpui_strip_chart_opens_draws_rows_and_saves_them`) | S10c (CI run 46121632090; on screen: L34) |
| editors.drum_grid | Editors | Drum Grid | ⌘4 | true | S10d (`gpui_drum_grid_paints_and_erases_by_element`) | S10d (CI run 46143767072; on screen: L35) |
| editors.audio_editor | Editors | Audio Editor | ⌘5 | true | S10f (`gpui_edits_a_region_in_the_audio_editor`) | S10f (CI run 46571354712) |
| editors.piano_roll_window | Editors | Open Piano Roll in Window | ⌥⌘1 | true | S10e (on screen: M30) | S10e (CI run 46299979374; on screen: L36) |
| editors.list_window | Editors | Open List in Window | ⌥⌘2 | true | S10e (on screen: M30) | S10e (CI run 46299979374; on screen: L36) |
| editors.strip_chart_window | Editors | Open Strip Chart in Window | ⌥⌘3 | true | S10e (on screen: M30) | S10e (CI run 46299979374; on screen: L36) |
| editors.drum_grid_window | Editors | Open Drum Grid in Window | ⌥⌘4 | true | S10e (`gpui_drum_grid_paints_in_a_torn_window`) | S10e (CI run 46299979374) |
| editors.close_detail | Editors | Close Detail Editor |  | true | S4; from an editor window it closes that window: S10m (`gpui_close_detail_closes_an_editor_window`) | S4, S10m (CI run 46862644538) |
| editors.insert_event | Editors | Insert Event | ⌘I | true | S4 | S4 |
| editors.nudge_earlier | Editors | Nudge Earlier | ⌥← | true | S10b | S10b (CI run 46095836737) |
| editors.nudge_later | Editors | Nudge Later | ⌥→ | true | S10b (`gpui_nudge_moves_the_selection_and_says_why_not`) | S10b (CI run 46095836737) |
| editors.nudge_up | Editors | Nudge Up | ⌥↑ | true | S10b | S10b (CI run 46095836737) |
| editors.nudge_down | Editors | Nudge Down | ⌥↓ | true | S10b | S10b (CI run 46095836737) |
| editors.snap | Editors | Snap to Grid | G | true | S4 | S4 |

### Modify

| ID | Menu | Title | Shortcut | Menu item | Mac | Linux |
|---|---|---|---|---|---|---|
| modify.select_by_rule | Modify | Select by Rule… | ⌃⌘S | true | S10b | S10b (CI run 46095836737; no Linux key: ⌃⌘ yields to the ⌘ chord) |
| modify.transpose | Modify | Transpose… | ⌃⌘T | true | S10b (`gpui_modify_panel_transposes_saves_a_template_and_repeats`) | S10b (CI run 46095836737) |
| modify.quantize | Modify | Quantize… | ⌃⌘U | true | S10b | S10b (CI run 46095836737) |
| modify.change | Modify | Change Values… | ⌃⌘M | true | S10b | S10b (CI run 46095836737) |
| modify.move | Modify | Move… | ⌃⌘V | true | S10b (`gpui_modify_exact_mode_toggles_and_move_applies`) | S10b (CI run 46095836737; no Linux key: ⌃⌘ yields to the ⌘ chord) |
| modify.again | Modify | Modify Again | ⌃⌘R | true | S10b (`gpui_modify_panel_transposes_saves_a_template_and_repeats`, `gpui_modify_exact_mode_toggles_and_move_applies`) | S10b (CI run 46095836737) |
| modify.template | Modify | Templates |  | true | S10b (`gpui_modify_panel_transposes_saves_a_template_and_repeats`) | S10b (CI run 46095836737) |
| modify.exact_mode | Modify | Exact Mode | ⌃⌘E | true | S10b (`gpui_modify_exact_mode_toggles_and_move_applies`) | S10b (CI run 46095836737) |
| modify.quantize_notes | Modify | Quantize Notes |  | false | S10b | S10b (CI run 46095836737) |
| modify.transpose_notes | Modify | Transpose Notes |  | false | S10b | S10b (CI run 46095836737) |
| modify.velocity_notes | Modify | Change Velocity |  | false | S10b | S10b (CI run 46095836737) |

### Sequence

| ID | Menu | Title | Shortcut | Menu item | Mac | Linux |
|---|---|---|---|---|---|---|
| sequence.make_reference | Sequence | Make Reference from Selection | ⌥⌘R | true | S10m (`references` tests, `gpui_references_open_back_make_and_flatten`) | S10m (CI run 46862644538) |
| sequence.back | Sequence | Back to Parent Sequence | ⌘[ | true | S10m (`references` tests, `gpui_references_open_back_make_and_flatten`) | S10m (CI run 46862644538) |

### Region

| ID | Menu | Title | Shortcut | Menu item | Mac | Linux |
|---|---|---|---|---|---|---|
| region.normalize | Region | Normalize… |  | true | S10g (`region_commands` tests, `gpui_regions_normalize_and_fade_to_cursor`; on screen: M32) | S10g (CI run 46621383497; on screen: L38) |
| region.fade_in_to_cursor | Region | Fade In to Cursor |  | true | S10g (`region_commands` tests, `gpui_regions_normalize_and_fade_to_cursor`; on screen: M32) | S10g (CI run 46621383497; on screen: L38) |
| region.fade_out_from_cursor | Region | Fade Out from Cursor |  | true | S10g (`region_commands` tests, `gpui_regions_normalize_and_fade_to_cursor`; on screen: M32) | S10g (CI run 46621383497; on screen: L38) |
| region.remove_fades | Region | Remove Fades |  | true | S10g (`region_commands` tests, `gpui_regions_normalize_and_fade_to_cursor`; on screen: M32) | S10g (CI run 46621383497; on screen: L38) |
| region.crossfade | Region | Crossfade |  | true | S10g (`region_commands` tests, `gpui_crossfades_over_the_channel`; on screen: M32) | S10g (CI run 46621383497; on screen: L38) |
| region.set_fade_shape | Region | Set Fade Shape |  | false | S10g (`region_commands` tests, `gpui_crossfades_over_the_channel`) | S10g (CI run 46621383497) |
| region.remove_crossfade | Region | Remove Crossfade |  | true | S10g (`region_commands` tests, `gpui_crossfades_over_the_channel`; on screen: M32) | S10g (CI run 46621383497; on screen: L38) |
| region.open_external | Region | Open in External Editor |  | true | S10g (`region_commands` tests, `gpui_edits_a_region_through_the_stub_editor`; on screen: M32) | S10g (CI run 46977203173; on screen: L38) |
| region.reload_external | Region | Reload External Edit |  | true | S10g (`region_commands` tests, `gpui_edits_a_region_through_the_stub_editor`; on screen: M32) | S10g (CI run 46977203173; on screen: L38) |

### Drum

| ID | Menu | Title | Shortcut | Menu item | Mac | Linux |
|---|---|---|---|---|---|---|
| drum.add_row | Drum | Add Drum Row |  | true | S10d (e2e) | S10d (CI run 46143767072) |
| drum.show_velocity | Drum | Show Velocity |  | true | S10d | S10d (CI run 46143767072) |
| drum.split_row | Drum | Split Row to Own Track |  | true | S10d | S10d (CI run 46143767072) |
| drum.remove_row | Drum | Remove Drum Row |  | true | S10d | S10d (CI run 46143767072) |
| drum.timeline | Drum | Timeline View |  | true | S10d (e2e) | S10d (CI run 46143767072) |

### Transport

| ID | Menu | Title | Shortcut | Menu item | Mac | Linux |
|---|---|---|---|---|---|---|
| transport.play_stop | Transport | Play / Stop | Space | true | S1, S3 | S1, S3 |
| transport.stop | Transport | Stop | S | true | S1, S3 | S1, S3 |
| transport.play | Transport | Play |  | false | S3 | S3 |
| transport.play_selection | Transport | Play Selection | ⌥Space | true | S3 | S3 |
| transport.play_from_selection | Transport | Play from Selection | ⇧Space | true | S3 | S3 |
| transport.play_from_edit_in | Transport | Play from Edit-In | Y | true | S3 | S3 |
| transport.record | Transport | Record | R | true | S8a, S8b (R, channel and the Record button; look check open) | S8a, S8b (R, channel and the Record button; look check open) |
| transport.scrub | Transport | Scrub | K | true | S3 | S3 |
| transport.return_to_start | Transport | Return to Start | Return | true | S3 | S3 |
| transport.rewind | Transport | Rewind | ⇧, | true | S3 (keypad key: gap, see below) | S3 (keypad key: gap) |
| transport.fast_forward | Transport | Fast Forward | ⇧. | true | S3 (keypad key: gap, see below) | S3 (keypad key: gap) |
| transport.previous_marker | Transport | Previous Marker | , | true | S3 | S3 |
| transport.next_marker | Transport | Next Marker | . | true | S3 | S3 |
| transport.loop | Transport | Loop | L | true | S3 | S3 |
| transport.set_loop_range | Transport | Set Loop Range |  | false | S88 (new: Swift had none; `loop_range_commands_preview_with_a_sequence`, `set_loop_range_over_the_channel_checks_its_ends`, `a_loop_range_previews_as_its_sequences_item`, `gpui_loops_a_set_range_over_the_channel`; on screen: M52) || S88 (CI run 47550336772) |
| transport.clear_loop_range | Transport | Clear Loop Range |  | true | S88 (new: Swift had none; `clear_loop_range_is_enabled_only_with_a_range`, `set_and_clear_from_the_channel_leave_loop_alone`; on screen: M52) || S88 (CI run 47550336772) |
| transport.loop_to_selection | Transport | Set Loop to Selection |  | true | S88 (new: Swift had none; `set_loop_to_selection_sets_the_shown_sequences_range`, `set_loop_to_selection_turns_loop_on`; on screen: M52) || S88 (CI run 47550336772) |
| transport.insert_tempo | Transport | Insert Tempo Change |  | true | S88 (new: Swift had none; `insert_tempo_from_the_menu_inserts_at_the_playhead_and_shows_the_row`, `a_given_value_opens_no_list`, `insert_tempo_and_meter_build_from_the_song`, `inserting_tempo_and_meter_previews_what_runs`, `gpui_inserts_tempo_and_meter_changes_at_the_playhead`; on screen: M52) || S88 (CI run 47550336772) |
| transport.insert_meter | Transport | Insert Meter Change |  | true | S88 (new: Swift had none; `insert_meter_from_the_menu_goes_to_the_next_barline`, `insert_tempo_and_meter_build_from_the_song`, `inserting_tempo_and_meter_previews_what_runs`, `gpui_inserts_tempo_and_meter_changes_at_the_playhead`; on screen: M52) || S88 (CI run 47550336772) |
| transport.overdub | Transport | Overdub | O | true | S8a, S8b (the check mark) | S8a, S8b (the check mark) |
| transport.punch | Transport | Punch | I | true | S8a, S8b (the check mark) | S8a, S8b (the check mark) |
| transport.click | Transport | Click |  | true | S8a, S8b (the check mark) | S8a, S8b (the check mark) |
| transport.set_click_level | Transport | Click Level |  | false | S8a | S8a |
| transport.set_click_mode | Transport | Click Mode |  | false | S8a | S8a |
| transport.go_position | Transport | Go to Position Field | P | true | S3 | S3 |
| transport.go_edit_in | Transport | Go to Edit-In Field | E | true | S3 | S3 |
| transport.go_punch | Transport | Go to Punch Fields | U | true | S8b (U and channel; folded, » opens at Punch In) | S8b (U and channel; folded, » opens at Punch In) |
| transport.arm_previous | Transport | Arm Previous Track | ⌥⇧↑ | true | S8a | S8a |
| transport.arm_next | Transport | Arm Next Track | ⌥⇧↓ | true | S8a | S8a |
| marker.add | Transport | Add Marker |  | false | S8a | S8a |
| marker.rename | Transport | Rename Marker |  | false | S8a | S8a |
| marker.remove | Transport | Remove Marker |  | false | S8a | S8a |

### Step

| ID | Menu | Title | Shortcut | Menu item | Mac | Linux |
|---|---|---|---|---|---|---|
| step.entry | Step | Step Entry | T | true | S8a, S8b (key, channel and the Step menu) | S8a, S8b (key, channel and the Step menu) |
| step.whole | Step | Whole Note | 1 | true | S8a, S8b (key, channel and the Step menu; keypad twin: gap) | S8a, S8b (key, channel and the Step menu; keypad twin: gap) |
| step.half | Step | Half Note | 2 | true | S8a, S8b (key, channel and the Step menu; keypad twin: gap) | S8a, S8b (key, channel and the Step menu; keypad twin: gap) |
| step.quarter | Step | Quarter Note | 3 | true | S8a, S8b (key, channel and the Step menu; keypad twin: gap) | S8a, S8b (key, channel and the Step menu; keypad twin: gap) |
| step.eighth | Step | Eighth Note | 4 | true | S8a, S8b (key, channel and the Step menu; keypad twin: gap) | S8a, S8b (key, channel and the Step menu; keypad twin: gap) |
| step.sixteenth | Step | Sixteenth Note | 5 | true | S8a, S8b (key, channel and the Step menu; keypad twin: gap) | S8a, S8b (key, channel and the Step menu; keypad twin: gap) |
| step.thirty_second | Step | Thirty-Second Note | 6 | true | S8a, S8b (key, channel and the Step menu; keypad twin: gap) | S8a, S8b (key, channel and the Step menu; keypad twin: gap) |
| step.dot | Step | Dotted | . | true | S8a, S8b (key, channel and the Step menu; keypad twin: gap) | S8a, S8b (key, channel and the Step menu; keypad twin: gap) |
| step.triplet | Step | Triplet | / | true | S8a, S8b (key, channel and the Step menu; keypad twin: gap) | S8a, S8b (key, channel and the Step menu; keypad twin: gap) |
| step.tie | Step | Tie | = | true | S8a, S8b (key, channel and the Step menu; keypad twin: gap) | S8a, S8b (key, channel and the Step menu; keypad twin: gap) |
| step.rest | Step | Rest | 0 | true | S8a, S8b (key, channel and the Step menu; keypad twin: gap) | S8a, S8b (key, channel and the Step menu; keypad twin: gap) |
| step.delete_last | Step | Delete Last Step | Delete | true | S8a, S8b (key, channel and the Step menu) | S8a, S8b (key, channel and the Step menu) |
| step.notes | Step | Enter Notes |  | false | S8a | S8a |

### Automation

| ID | Menu | Title | Shortcut | Menu item | Mac | Linux |
|---|---|---|---|---|---|---|
| automation.mode.off | Automation | Off |  | true | S6b | S6b |
| automation.mode.read | Automation | Read |  | true | S6b | S6b |
| automation.mode.touch | Automation | Touch |  | true | S6b | S6b |
| automation.mode.latch | Automation | Latch |  | true | S6b | S6b |
| automation.mode.write | Automation | Write |  | true | S6b | S6b |
| automation.mode.trim | Automation | Trim |  | true | S6b | S6b |
| automation.suspend | Automation | Suspend Automation |  | true | S6b | S6b |

### Window

| ID | Menu | Title | Shortcut | Menu item | Mac | Linux |
|---|---|---|---|---|---|---|
| window.mixer | Window | Mixer | ⌥⌘M | true | S6a | S6a |
| window.plugin_manager | Window | Plugin Manager | ⌥⌘P | true | S10a (`gpui_plugin_manager_lists_toggles_and_rescans`; on screen: M26) | S10a (CI run 46060100604; on screen: L32) |
| window.media_pool | Window | Media Pool |  | true | S10j (`media_pool` tests, `gpui_media_pool_and_song_notes_over_the_channel`) | S10j (CI run 46766261639) |
| window.song_notes | Window | Song Notes |  | true | S10j (`song_notes` tests, `gpui_media_pool_and_song_notes_over_the_channel`) | S10j (CI run 46766261639) |

### Track

| ID | Menu | Title | Shortcut | Menu item | Mac | Linux |
|---|---|---|---|---|---|---|
| lane.set_input | Track | Set Track Input |  | false | S8c | S8c |
| lane.set_monitor | Track | Set Track Monitor |  | false | S8c | S8c |
| lane.set_output | Track | Set Track Output |  | false | S10h (`track_routing` tests, `gpui_track_routing_and_make_mine_over_the_channel`; on screen: M33) | S10h (CI run 46699195908; on screen: L39) |
| lane.set_input_fx | Track | Set Input Effects |  | false | S10h (`track_routing_channel` tests, `gpui_track_routing_and_make_mine_over_the_channel`) | S10h (CI run 46699195908) |
| lane.set_mpe | Track | Set Track MPE |  | false | S10h (`track_routing_channel` and `track_routing_mpe` tests, `gpui_track_routing_and_make_mine_over_the_channel`; on screen: M33) | S10h (CI run 46699195908; on screen: L39) |
| lane.track_synth | Track | Track Synth |  | false | S10h (`track_routing_channel` tests, `gpui_track_routing_and_make_mine_over_the_channel`; the sheet: S10i (`destination_sheets`)) | S10h (CI run 46699195908) |
| track.new_audio | Track | New Audio Track | ⌥⌘A | true | S2 | S2 |
| track.new_instrument | Track | New Instrument Track | ⌥⌘S | true | S2 | S2 |
| track.new_midi | Track | New MIDI Track | ⌥⌘X | true | S2 | S2 |
| track.duplicate | Track | Duplicate Track |  | true | S2 | S2 |
| track.delete | Track | Delete Track |  | true | S2 | S2 |
| track.rename | Track | Rename Track |  | true | S2 | S2 |
| track.make_mine | Track | Make Mine |  | true | S10h (`tracks` tests, `gpui_track_routing_and_make_mine_over_the_channel`; on screen: M33) | S10h (CI run 46699195908; on screen: L39) |
| track.choose_take | Track | Choose Take |  | true | S10h (`take_commands` tests, `gpui_takes_and_layered_midi_loop_over_the_channel`; on screen: M33) | S10h (CI run 46699195908; on screen: L39) |
| track.rename_take | Track | Rename Take |  | true | S10h (`take_commands` tests, `gpui_takes_and_layered_midi_loop_over_the_channel`; on screen: M33) | S10h (CI run 46699195908; on screen: L39) |
| track.delete_take | Track | Delete Take |  | true | S10h (`take_commands` tests, `gpui_takes_and_layered_midi_loop_over_the_channel`; on screen: M33) | S10h (CI run 46699195908; on screen: L39) |
| track.set_instrument | Track | Set Track Instrument |  | false | Stems import (`mixer_chores` and `co_producer_channel` tests, `gpui_imports_a_stems_folder`; by hand, with Co-Producer: M43) | Stems import (CI run 47108797705) |
| track.new_plugin_instrument | Track | New Plug-in Instrument Track |  | false | S10a | S10a (CI run 46060100604) |

### Mixer

| ID | Menu | Title | Shortcut | Menu item | Mac | Linux |
|---|---|---|---|---|---|---|
| automation.set_mode | Mixer | Set Automation Mode |  | false | S6a | S6a |
| automation.gesture | Mixer | Automation Gesture |  | false | S6a | S6a |
| automation.release_all | Mixer | Release Channel Touches |  | false | S6a | S6a |
| automation.write | Mixer | Write Automation |  | false | S10l (`automation_write_on_the_developer_channel`; on the Co-Producer socket only through `co_producer.apply`) | S10l (CI run 46851446070) |
| mixer.new_bus | Mixer | New Bus |  | false | S6a | S6a |
| mixer.make_mine | Mixer | Make Mine |  | false | S10h (`mixer_commands` and GPUI strip tests; a marked strip is not reachable over the channel; on screen: M33) | S10h (CI run 46699195908; on screen: L39) |
| mixer.set_colour | Mixer | Colour |  | false | S6b | S6b |
| mixer.set_strip | Mixer | Set Strip |  | false | S6b | S6b |
| mixer.set_output | Mixer | Set Strip Output |  | false | S6b | S6b |
| mixer.add_send | Mixer | Add Send |  | false | S6b | S6b |
| mixer.set_send | Mixer | Set Send |  | false | S6b | S6b |
| mixer.remove_send | Mixer | Remove Send |  | false | S6b | S6b |
| mixer.add_insert | Mixer | Add Insert |  | false | S10a (`gpui_plugin_inserts_and_eq_over_the_channel`) | S10a (CI run 46060100604) |
| mixer.remove_insert | Mixer | Remove Insert |  | false | S10a (`gpui_plugin_inserts_and_eq_over_the_channel`) | S10a (CI run 46060100604) |
| mixer.move_insert | Mixer | Move Insert |  | false | S10a (`gpui_plugin_inserts_and_eq_over_the_channel`) | S10a (CI run 46060100604) |
| mixer.set_bypass | Mixer | Bypass Insert |  | false | S10a (`gpui_plugin_inserts_and_eq_over_the_channel`) | S10a (CI run 46060100604) |
| mixer.set_eq | Mixer | Set EQ |  | false | S10a (`gpui_plugin_inserts_and_eq_over_the_channel`) | S10a (CI run 46060100604; the test plug-in stands in for Multi-Q where it isn't built; H5 builds Multi-Q for Linux as well: with it, the same test inserts it) (H5: CI run 47358415311) |
| mixer.set_param | Mixer | Set Plug-in Parameter |  | false | S10a (`gpui_plugin_inserts_and_eq_over_the_channel`) | S10a (CI run 46060100604) |
| mixer.remove_bus | Mixer | Remove Bus |  | false | S6b | S6b |
| mixer.new_group | Mixer | Group |  | true | S6b | S6b |
| mixer.rename_group | Mixer | Rename Group |  | false | S6b | S6b |
| mixer.set_group_colour | Mixer | Group Colour |  | false | S6b | S6b |
| mixer.add_to_group | Mixer | Add to Group |  | false | S6b | S6b |
| mixer.remove_from_group | Mixer | Remove from Group |  | false | S6b | S6b |
| mixer.set_group_links | Mixer | Group Links |  | false | S6b | S6b |
| mixer.delete_group | Mixer | Ungroup |  | true | S6b | S6b |
| mixer.new_vca | Mixer | New VCA |  | true | S6b | S6b |
| mixer.rename_vca | Mixer | Rename VCA |  | false | S6b | S6b |
| mixer.set_vca_colour | Mixer | VCA Colour |  | false | S6b | S6b |
| mixer.assign_vca | Mixer | Assign to VCA |  | false | S6b | S6b |
| mixer.unassign_vca | Mixer | Remove from VCA |  | false | S6b | S6b |
| mixer.set_vca | Mixer | Set VCA |  | false | S6b | S6b |
| mixer.delete_vca | Mixer | Delete VCA |  | false | S6b | S6b |

### Locators

| ID | Menu | Title | Shortcut | Menu item | Mac | Linux |
|---|---|---|---|---|---|---|
| locator.go_0 | Locators | Go to Locator 0 | 0 | false | S8a | S8a |
| locator.go_1 | Locators | Go to Locator 1 | 1 | false | S8a | S8a |
| locator.go_2 | Locators | Go to Locator 2 | 2 | false | S8a | S8a |
| locator.go_3 | Locators | Go to Locator 3 | 3 | false | S8a | S8a |
| locator.go_4 | Locators | Go to Locator 4 | 4 | false | S8a | S8a |
| locator.go_5 | Locators | Go to Locator 5 | 5 | false | S8a | S8a |
| locator.go_6 | Locators | Go to Locator 6 | 6 | false | S8a | S8a |
| locator.go_7 | Locators | Go to Locator 7 | 7 | false | S8a | S8a |
| locator.go_8 | Locators | Go to Locator 8 | 8 | false | S8a | S8a |
| locator.go_9 | Locators | Go to Locator 9 | 9 | false | S8a | S8a |
| locator.set_0 | Locators | Set Locator 0 | ⌥0 | false | S8a | S8a |
| locator.set_1 | Locators | Set Locator 1 | ⌥1 | false | S8a | S8a |
| locator.set_2 | Locators | Set Locator 2 | ⌥2 | false | S8a | S8a |
| locator.set_3 | Locators | Set Locator 3 | ⌥3 | false | S8a | S8a |
| locator.set_4 | Locators | Set Locator 4 | ⌥4 | false | S8a | S8a |
| locator.set_5 | Locators | Set Locator 5 | ⌥5 | false | S8a | S8a |
| locator.set_6 | Locators | Set Locator 6 | ⌥6 | false | S8a | S8a |
| locator.set_7 | Locators | Set Locator 7 | ⌥7 | false | S8a | S8a |
| locator.set_8 | Locators | Set Locator 8 | ⌥8 | false | S8a | S8a |
| locator.set_9 | Locators | Set Locator 9 | ⌥9 | false | S8a | S8a |
| locator.clear_0 | Locators | Clear Locator 0 | ⌥⇧0 | false | S8a (US layout; see gaps) | S8a (US layout; see gaps) |
| locator.clear_1 | Locators | Clear Locator 1 | ⌥⇧1 | false | S8a (US layout; see gaps) | S8a (US layout; see gaps) |
| locator.clear_2 | Locators | Clear Locator 2 | ⌥⇧2 | false | S8a (US layout; see gaps) | S8a (US layout; see gaps) |
| locator.clear_3 | Locators | Clear Locator 3 | ⌥⇧3 | false | S8a (US layout; see gaps) | S8a (US layout; see gaps) |
| locator.clear_4 | Locators | Clear Locator 4 | ⌥⇧4 | false | S8a (US layout; see gaps) | S8a (US layout; see gaps) |
| locator.clear_5 | Locators | Clear Locator 5 | ⌥⇧5 | false | S8a (US layout; see gaps) | S8a (US layout; see gaps) |
| locator.clear_6 | Locators | Clear Locator 6 | ⌥⇧6 | false | S8a (US layout; see gaps) | S8a (US layout; see gaps) |
| locator.clear_7 | Locators | Clear Locator 7 | ⌥⇧7 | false | S8a (US layout; see gaps) | S8a (US layout; see gaps) |
| locator.clear_8 | Locators | Clear Locator 8 | ⌥⇧8 | false | S8a (US layout; see gaps) | S8a (US layout; see gaps) |
| locator.clear_9 | Locators | Clear Locator 9 | ⌥⇧9 | false | S8a (US layout; see gaps) | S8a (US layout; see gaps) |

### Record

| ID | Menu | Title | Shortcut | Menu item | Mac | Linux |
|---|---|---|---|---|---|---|
| record.keep_pass | Record | Keep Loop Pass |  | false | S8a | S8a |
| record.discard_pass | Record | Discard Since Last Keep |  | false | S8a | S8a |
| record.set | Record | Record Options |  | false | S8a | S8a |
| record.recover | Record | Recover Recordings |  | false | S8a | S8a (import), S10r (Trash: `trash_xdg` tests; CI run 47424122067; by hand: L54) |

### Media

| ID | Menu | Title | Shortcut | Menu item | Mac | Linux |
|---|---|---|---|---|---|---|
| media.compact | Media | Compact Media |  | false | S10j (`media_pool` tests, `gpui_media_pool_and_song_notes_over_the_channel`) | S10j (CI run 46766261639) |
| media.rename | Media | Rename Media… |  | false | S10j (`media_pool` tests, `gpui_media_pool_and_song_notes_over_the_channel`) | S10j (CI run 46766261639) |

### MIDI

| ID | Menu | Title | Shortcut | Menu item | Mac | Linux |
|---|---|---|---|---|---|---|
| midi.inject | MIDI | Inject MIDI |  | false | S8a | S8a |

### Audio

| ID | Menu | Title | Shortcut | Menu item | Mac | Linux |
|---|---|---|---|---|---|---|
| audio.set | Audio | Audio Settings |  | false | S9a | S9a |

### Destination

| ID | Menu | Title | Shortcut | Menu item | Mac | Linux |
|---|---|---|---|---|---|---|
| destination.set_return_latency | Destination | Set Return Latency |  | false | S10i (`destination_commands` and `gpui_destinations_over_the_channel`) | S10i (CI run 46748417401) |
| destination.set_sound | Destination | Set Built-in Synth Sound |  | false | S10i (`destination_commands` and `gpui_destinations_over_the_channel`) | S10i (CI run 46748417401) |
| destination.set_midi_mix | Destination | Set MIDI Mix |  | false | S6b (`midi_strips.rs` `set_midi_mix_*`, `gpui_midi_mix_reaches_state_get`) | |
| destination.set_mpe | Destination | Set Destination MPE |  | false | S10h (`track_routing_channel` and `track_routing_mpe` tests, `gpui_track_routing_and_make_mine_over_the_channel`; on screen: M33) | S10h (CI run 46699195908; on screen: L39) |
| destination.measure_return | Destination | Measure Return Latency |  | false | S10i (`control_measure`, `destination_sheets` and `gpui_tracks_the_fake_synth`) | S10i (CI run 46748417401) |
| destination.add_midi | Destination | New MIDI Destination |  | false | S10i (`destination_commands` and `gpui_destinations_over_the_channel`) | S10i (CI run 46748417401) |
| destination.edit_midi | Destination | Edit Destination |  | false | S10i (`destination_commands` and `gpui_destinations_over_the_channel`) | S10i (CI run 46748417401) |

### Surfaces

| ID | Menu | Title | Shortcut | Menu item | Mac | Linux |
|---|---|---|---|---|---|---|
| surface.add | Surfaces | Add Surface |  | false | S9d | S9d (CI; offline fake transport); live ports by the ALSA sequencer: H3 (`seq_live` and Task 9's live check on the box; on screen: L58) |
| surface.remove | Surfaces | Remove Surface |  | false | S9d | S9d (CI; offline fake transport); live ports by the ALSA sequencer: H3 (`seq_live` and Task 9's live check on the box; on screen: L58) |
| surface.inject | Surfaces | Inject Surface Bytes |  | false | S9d | S9d (CI) |
| surface.learn | Surfaces | MIDI Learn |  | false | S9d | S9d (CI; offline fake transport); live ports by the ALSA sequencer: H3 (`seq_live` and Task 9's live check on the box; on screen: L58) |
| surface.unlearn | Surfaces | Remove MIDI Learn |  | false | S9d | S9d (CI; offline fake transport); live ports by the ALSA sequencer: H3 (`seq_live` and Task 9's live check on the box; on screen: L58) |

### Settings

| ID | Menu | Title | Shortcut | Menu item | Mac | Linux |
|---|---|---|---|---|---|---|
| plugins.new_channel_eq | Settings | Put an EQ on New Channels |  | false | S9c | S9c |
| plugins.install_multiq | Settings | Install Multi-Q for Other Apps |  | false | S9c | S9c (unavailable on Linux: the install is an AU feature, and the app reports "Multi-Q is not in this build of VizDAW.") |
| plugins.default_eq | Settings | EQ for New Channels |  | false | S9c | S9c |
| settings.co_producer | Settings | Co-Producer |  | false | S10l (`co_producer_channel`, `settings_co_producer`; `gpui_co_producer_over_mcp`) | S10l (CI run 46851446070) |
| settings.co_producer_answer | Settings | Answer Co-Producer Approval |  | false | S10l (`co_producer_sheet`; `gpui_co_producer_approval_over_mcp`) | S10l (CI run 46851446070) |
| settings.co_producer_metrics | Settings | Count Where My Time Goes |  | false | S10l (`co_producer_channel`, `co_producer_probe`; `gpui_co_producer_time_over_mcp`) | S10l (CI run 46851446070) |
| settings.delete_time_records | Settings | Delete All Time Records |  | false | S10l (`settings_co_producer`; `gpui_co_producer_time_over_mcp`) | S10l (CI run 46851446070) |

### Key Bindings

| ID | Menu | Title | Shortcut | Menu item | Mac | Linux |
|---|---|---|---|---|---|---|
| keys.save | Key Bindings | Save Key Bindings… |  | false | S9c | S9c |
| keys.load | Key Bindings | Load Key Bindings… |  | false | S9c | S9c |
| keys.reset | Key Bindings | Reset Key Bindings |  | false | S9c | S9c |

## Windows

Confirmed from the scenes in `app/Sources/VizDAW/VizDAWApp.swift`, the
Window menu in `AppCommands.swift`, and a grep of `showWindow(`, `NSWindow(`
and `NSPanel` in `app/Sources/VizDAW` and `app/Sources/VizDAWEditors`
(AppKit windows: plug-in editors, Built-in Synth, Modify panel, torn-off
editors). The record popover is a popover, not a window.

| Window | Kind | Mac | Linux |
|---|---|---|---|
| Document window (one per project) | `WindowGroup(for: UUID)` | S1 | S1 |
| Torn-off editor: Piano Roll | `DetailEditorKind.pianoRoll` (⌥⌘1) | S10e | S10e (CI run 46299979374) |
| Torn-off editor: List | `DetailEditorKind.list` (⌥⌘2) | S10e | S10e (CI run 46299979374) |
| Torn-off editor: Strip Chart | `DetailEditorKind.stripChart` (⌥⌘3) | S10e | S10e (CI run 46299979374) |
| Torn-off editor: Drum Grid | `DetailEditorKind.drumGrid` (⌥⌘4) | S10e (e2e) | S10e (CI run 46299979374) |
| Plug-in editor window (one per insert or instrument slot) | `PluginWindows.show`, AppKit `NSWindow` (`PluginWindows.swift`) | H2 (CLAP editor and parameter list by e2e; AU and VST3 editors open in `manual-checks.md`) | H2 (CLAP and VST3 X11 editors, parameter list and Built-in Synth by CI e2e under Xvfb; real-session checks in `manual-checks.md`) |
| Built-in Synth window | `BuiltinSynthWindow.swift`, AppKit `NSWindow` | H2 | H2 |
| Modify panel (floating, one per document) | `ModifyPanels.show`, AppKit `NSPanel` (`ModifyPanel.swift`) | S10b (`gpui_modify_panel_transposes_saves_a_template_and_repeats`; on screen: M27) | S10b (CI run 46095836737; on screen: L33) |
| Mixer | `mixer` | S6a + S6b (strips, master, buses, meters, sends, groups, VCAs, slots without editors, MIDI strips), S10a (slots with the browser) | S6a + S6b (same), S10a (CI run 46060100604) |
| Media Pool | `media-pool` | S10j (window and right pane; on screen: M35) | S10j (CI run 46766261639; on screen: L41) |
| Plugin Manager | `plugins` | S10a (`gpui_plugin_manager_lists_toggles_and_rescans`; on screen: M26) | S10a (CI run 46060100604; on screen: L32) |
| Song Notes | `window.song_notes` (opens the notes file in the system's editor, not a window of its own) | S10j (`song_notes` tests; the channel answers the path; on screen: M35) | S10j (CI run 46766261639; on screen: L41) |
| Licences | `licences` | S10k (`licences` tests in vizdaw-app and `licences_window` tests in vizdaw-gpui; on screen: M36); `THIRD-PARTY.txt` in the package: release slice (on screen: M56) | S10k (CI run 46800483293; on screen: L42); `THIRD-PARTY.txt` in the .deb: release slice (on screen: L65) |
| About | `app.about` (VizDAW menu, first item; `--version` prints the version) | Release slice (`about` tests in vizdaw-app and vizdaw-gpui; on screen: M56) | Release slice (same tests; on screen: L65) |
| Settings: Appearance | Settings tab | S9b (user themes: deferred by the owner, 2026-12-01; the themes' drawing styles: S10t, rows under "Themes and the channel strip") | S9b (CI; on screen: L27) |
| Settings: Editing | Settings tab | S9c (no consumers yet: backlog) | S9c (CI; on screen: owner check) |
| Settings: Keys | Settings tab | S9c, S9d (Learn MIDI) | S9c, S9d (CI 45941286835; Learn MIDI; on screen: L28) |
| Settings: Audio | Settings tab | S9a | S9a (CI; on screen: L26) |
| Settings: Recording | Settings tab | S9a | S9a (CI; on screen: L26) |
| Settings: Automation | Settings tab | S9a | S9a (CI; on screen: L26) |
| Settings: Surfaces | Settings tab | S9d (on screen: M23, M24) | S9d (CI; offline fake transport; on screen: L30); live ports by the ALSA sequencer: H3 (`seq_live` and Task 9's live check on the box; on screen: L58) |
| Settings: Plug-ins | Settings tab | S9c | S9c (CI; no bundled EQ) |
| Settings: Co-Producer | Settings tab | S10l (`settings_co_producer`; on screen: M37) | S10l (CI run 46851446070; on screen: L43) |

## Sheets and dialogs

From `.sheet(`, `.alert(`, `.confirmationDialog(`, `NSSavePanel` and
`NSOpenPanel` in `app/Sources/VizDAW`. A sheet without a title of its own is
listed by its Swift type. 23 `.sheet(` sites make 22 rows because MIDI Learn
Maps is opened from two places.

### Sheets

| Sheet | Where | Mac | Linux |
|---|---|---|---|
| Reference (`ReferenceSheet`) | document | S10m (tests in `crates/vizdaw-gpui/tests/arrangement.rs`; on screen: M38) | S10m (CI run 46862644538; on screen: L44) |
| Some audio files of this project are missing or changed (`RelinkSheet`) | document | S7 (sheet), S10j (Relink… from the pool; `gpui_relinks_imported_media`) | S10j (CI run 46766261639) |
| Bounce | document | S7a (`bounce` tests in vizdaw-gpui and vizdaw-app; on screen: M42) | S7a (CI run 47016753646) |
| Export for Another DAW | document | S7c (`tests/for_daw.rs`; on screen: M36) | |
| Export DAWproject | document | S7c (`tests/for_daw.rs`, the DAWproject sheet's tests; on screen: M36) | |
| Export AAF | document | S7c (`tests/aaf.rs`; on screen: M36) | |
| Import AAF | document | S7c (`tests/aaf.rs`; on screen: M36) | |
| Track synth (`TrackSynthSheet`, titled "Track" and the synth name) | document | S10i (`destination_sheets`; on screen: M34) | S10i (CI run 46748417401; on screen: L40) |
| New MIDI Destination | document | S10i (`destination_sheets`; on screen: M34) | S10i (CI run 46748417401; on screen: L40) |
| Destination editor (`DestinationEditorSheet`) | document | S10i (`destination_sheets`; on screen: M34) | S10i (CI run 46748417401; on screen: L40) |
| Co-Producer approval (`CoProducerApprovalSheet`) | document | S10l (`co_producer_sheet`; never under the channel: `settings.co_producer_answer`; on screen: M37) | S10l (CI run 46851446070; on screen: L43) |
| Import MIDI File | document | S7c (`tests/import_midi.rs`; on screen: M36) | |
| Export MIDI (`MidiExportSheet`) | document | S7c (`tests/export_midi.rs`; on screen: M36) | |
| Report: Export Report, Merge Report, Import Report (`ReportSheet`) | document | S7c (`tests/report.rs`; on screen: M36) | |
| Project Settings | document | S7c (`tests/project_settings.rs`; on screen: M36) | |
| Merge DAWproject | document | S7c (`tests/merge.rs`; on screen: M36) | |
| Customize Transport Bar | document and mixer windows | S9c (on screen: pending) | S9c (CI; on screen: L29) |
| MIDI Learn Maps | mixer and panes (two `.sheet(` sites, one sheet) | S9d (on screen: M25) | S9d (CI; on screen: L31) |
| Comment (`CommentSheet`) | sequence sidebar | S10n (`sheets` tests; never under the channel; on screen: M39) | S10n (CI run 46920014944; on screen: L45) |
| Key slot (`KeySlotSheet`) | sequence sidebar | S10n (`sheets` tests, `gpui_keyboard_slots_play_and_enter_references`; never under the channel; on screen: M39) | S10n (CI run 46920014944; on screen: L45) |
| Remove Old Co-Producer Copies? | Media Pool | S10j (`the_copies_offer_after_compact`; never under the channel; on screen: M35) | S10j (CI run 46766261639; on screen: L41) |
| Add Surface | Settings > Surfaces | S9d (on screen: M23, M24) | S9d (CI; offline fake transport; on screen: L30); live ports by the ALSA sequencer: H3 (`seq_live` and Task 9's live check on the box; on screen: L58) |

### Alerts and confirmations

| Alert | Where | Mac | Linux |
|---|---|---|---|
| Recovered Recordings | document | S7b, S8a (`record.recover`; never shown under the channel) | S7b, S8a, S10r (Move to Trash: `trash_xdg` tests; CI run 47424122067; by hand: L54) |
| Document alert (its title is set per error) | document | S7b (`alerts` tests; on screen: `controller-checks.md` 7b) | S7b (CI run 47016753646) |
| Replace question (MIDI import and export) | MidiSheets | S7c (`tests/import_midi.rs`, `tests/export_midi.rs`; on screen: M36) | |
| MIDI Learn alert (title set per error) | MIDI Learn Maps | S9d (a red line in the sheet when it is open) | S9d (CI; on screen: L31) |
| Surfaces alert (title set per error) | Settings > Surfaces | S9d | S9d (CI; offline fake transport); live ports by the ALSA sequencer: H3 (`seq_live` and Task 9's live check on the box; on screen: L58) |
| Delete notes and copies? | Settings > Co-Producer | S10l (`settings_co_producer`; the channel's delete asks nothing; on screen: M37) | S10l (CI run 46851446070; on screen: L43) |
| Delete all time records? | Settings > Co-Producer | S10l (`settings_co_producer`; the channel's delete asks nothing; on screen: M37) | S10l (CI run 46851446070; on screen: L43) |
| Delete this sequence and every reference to it? | sequence sidebar | S10n (`sequences_pane` tests; on screen: M39) | S10n (CI run 46920014944; on screen: L45) |
| Replace the (EQ name) in your Components folder? | Settings > Plug-ins | S9c | Linux gap (no bundled EQ) |

### File panels

20 `NSOpenPanel()`/`NSSavePanel()` sites make 20 rows; the folder panel
is one site used by four callers.

| Panel | Prompt | Mac | Linux |
|---|---|---|---|
| Open (project, MIDI, DAWproject or AAF): `chooseProject` | Open | S7 (on screen: pending) | S7 (owner's manual check) |
| Open Co-Producer copy: `chooseCoProducerCopy` | Open Copy | S7 (on screen: pending) | S7 (owner's manual check) |
| Import MIDI file: `chooseMidi` | Import | S7 (on screen: pending) | S7 (owner's manual check) |
| Save location: `chooseSaveLocation` | Save | S7 (on screen: pending) | S7 (owner's manual check) |
| Relink audio file: `chooseRelink` | Relink | S7 (on screen: pending) | S7 (owner's manual check) |
| Search folder for missing audio: `chooseFolder` | Search | S7 (on screen: pending) | S7 (owner's manual check) |
| Import audio files: `chooseAudio` | Import | S7 (on screen: pending) | S7 (owner's manual check) |
| Bounce file: `chooseBounceFile` | Bounce | S7 (on screen: pending) | S7 (owner's manual check) |
| Folder panel (shared site `chooseFolder(prompt:message:)`): bounce stems folder, MIDI export folder, export folder for another DAW, AAF export folder | Bounce, Export, Export Here | S7 (on screen: pending) | S7 (owner's manual check) |
| MIDI export file: `chooseMidiExportFile` | Export | S7 (on screen: pending) | S7 (owner's manual check) |
| Import DAWproject: `chooseDawprojectToOpen` | Import | S7 (on screen: pending) | S7 (owner's manual check) |
| Merge DAWproject (choose the original project): `chooseProjectToMerge` | Merge | S7 (on screen: pending) | S7 (owner's manual check) |
| Export DAWproject file: `chooseDawprojectFile` | Export | S7 (on screen: pending) | S7 (owner's manual check) |
| Import AAF: `chooseAafToOpen` | Import | S7 (on screen: pending) | S7 (owner's manual check) |
| Choose the MIDI file for the AAF file: `chooseMidiBesideAaf` | Choose | S7 (on screen: pending) | S7 (owner's manual check) |
| Choose folder for the AAF's missing audio: `chooseAafMediaFolder` | Choose | S7 (on screen: pending) | S7 (owner's manual check) |
| Report sheet Save as Text: `chooseReportText` | Save | S7 (on screen: pending) | S7 (owner's manual check) |
| Choose External Sample Editor | Choose | S7 (on screen: pending) | S7 (owner's manual check) |
| Keys settings: save keys file | (save panel) | S7 (on screen: pending) | S7 (owner's manual check) |
| Keys settings: open keys file | (open panel) | S7 (on screen: pending) | S7 (owner's manual check) |

## Icons (missed by the parity audits; slice 10s)

The audits looked at commands, windows and sheets, so they missed that the
GPUI app drew characters or nothing where the Swift app drew icons. The rows
are the groups of slice 10s's inventory
(`docs/superpowers/plans/2026-12-02-gpui-slice-10s-icons.md`). The tests are
in vizdaw-gpui's `icons.rs` where no file is named. Nobody has looked at the
icons on a screen yet: M44 and L51.

| Icons | Mac | Linux |
|---|---|---|
| Tool pickers: arrangement, Piano Roll, Drum Grid (1–3; icons only, by the owner's decision) | S10s (`the_tools_are_icons`, `the_drum_tools_are_icons`, `gpui_draws_the_icons_over_the_channel`; on screen: M44) | S10s (CI run 47136231092; on screen: L51) |
| Transport bar (4–14; Loop is an icon only, by the owner's decision) | S10s (`the_transport_bar_draws_its_icons`, `a_disabled_transport_button_draws_a_disabled_icon`, `a_command_button_fits_its_icon`, `a_folded_loop_stays_text`, `the_transport_hover_titles_are_swifts`; `command_icons_are_swifts` (vizdaw-app `bar_items.rs`); `gpui_draws_the_icons_over_the_channel`; the hover titles and the rest on screen: M44) | S10s (CI run 47136231092; on screen: L51) |
| Editor bars, and the Sequences pane's + (15–22) | S10s (`the_editor_bars_draw_their_icons`; on screen: M44) | S10s (CI run 47136231092; on screen: L51) |
| Banners, the status line and the empty states (23–33) | S10s (`the_banners_lead_with_their_icon`, `the_status_line_and_the_learn_banner_lead_with_an_icon`, `the_empty_states_show_their_icon`, `a_small_pane_still_shows_the_empty_text`; on screen: M44) | S10s (CI run 47136231092; on screen: L51) |
| Track headers, strips, menus, MIDI FX and Select and Modify (34–39, 41–44) | S10s (`a_track_header_shows_its_kind`, `the_strip_draws_its_icons`, `a_chosen_menu_item_has_a_check`, `remove_and_notice_icons`; on screen: M44) | S10s (CI run 47136231092; on screen: L51) |
| The check in the left MIDI strip's destination menu (40) | S10r (`a_pick_in_the_left_strip_sets_the_destination`; the check is `a_chosen_menu_item_has_a_check`'s; on screen: M47) | S10r (CI run 47424122067) |
| Sheets, the Media Pool and Settings (45–55), and the notes of the Import Stems Folder sheet, which is new in 27.1 | S10s (`a_sheets_warning_and_error_lead_with_an_icon`, `a_merge_warns_with_an_icon`, `the_stems_notes_lead_with_an_icon`, `the_report_and_the_pool_warn_with_an_icon`, `the_chosen_command_has_a_check`, `every_settings_tab_has_its_icon`; `the_fullest_tab_fits_its_window` (`settings_co_producer.rs`); on screen: M44) | S10s (CI run 47136231092; on screen: L51) |
| Brand glyphs: the Co-Producer badge, Loop and Settings › Automation in official builds, and the app's icon on macOS (56–58; used by the owner's decision of 2026-12-02) | S10s (`a_brand_build_has_the_glyphs_in_three_places`, which checks them only in a brand build, and `a_plain_build_has_the_mit_icons` (vizdaw-app `app_icon.rs`); `brand_build.rs`; `the_badge_draws_the_icon` (`co_producer_badge.rs`). The app's icon has no test. By eye, still open: M44) | S10s: the standard icons (CI run 47136231092); the owner's glyphs wait for the Linux packaging (host track H6) |
| Every icon is drawn, in every theme, and no name moved | S10s (`every_icon_draws_ink_at_every_size_in_every_theme`, `every_icon_is_drawn_somewhere`, `no_source_file_draws_a_stand_in_glyph`; `the_names_are_the_ones_before_the_icons` (`icon_names.rs`)) | S10s (CI run 47136231092) |
| Borrowed roles have their own drawings (0.2.4): the track kinds, Co-Producer, Modify and the Settings tabs | Sicons-024 (`the_borrowed_roles_have_their_own_drawing`, `each_case_has_a_role_of_its_own`, `the_icon_pins_agree`; on screen: M57) | icons-024 (CI run 47601145701; on screen: M57 on the Linux desktop) |
| Pictures and icons in menus: the shape, curve and wave menus, the ruler and List Insert menus, the Add Track menus | Sicons-024 (`the_shape_menus_show_their_pictures`, `the_modify_panels_menus_show_their_pictures`, `the_ruler_and_list_menus_show_insert_icons`, `the_add_track_menus_show_the_track_kinds`; on screen: M57) | icons-024 (CI run 47601145701; on screen: M57 on the Linux desktop) |
| Record mode, Follow and the loop fields | Sicons-024 (`the_record_mode_and_follow_are_icons`, `an_icon_only_bar_button_is_titled_by_its_help_else_its_name`, `the_loop_fields_lead_with_their_icon`, `the_bar_folds_as_before_at_1152`; the e2e `gpui_draws_the_icons_over_the_channel`; on screen: M57) | icons-024 (CI run 47601145701; on screen: M57 on the Linux desktop) |
| Editor bars and Select and Modify | Sicons-024 (`the_editor_bars_draw_their_new_icons`, `the_select_and_modify_headings_lead_with_icons`, `the_expression_menu_marks_pitch_bend`, `the_icon_toggles_say_their_name_on_hover`; on screen: M57) | icons-024 (CI run 47601145701; on screen: M57 on the Linux desktop) |
| Mixer, Sequences and input monitoring | Sicons-024 (`new_sequence_draws_its_icon`, `the_mixer_bar_and_sends_draw_their_icons`, `the_input_row_monitor_shows_its_mode`; on screen: M57) | icons-024 (CI run 47601145701; on screen: M57 on the Linux desktop) |

## Manual checks

Sources: `docs/testing/manual-checks.md` (the open list) and the README
(`app/README.md`, "Manual smoke test", numbered steps). Each heading below is
a group of by-eye steps the GPUI app must pass.

### `docs/testing/manual-checks.md`

| Heading | Mac | Linux |
|---|---|---|
| Co-Producer, time coaching and close prompts (README 395-438) | S10l (395–432 by hand: M37; 433–438: S2's close and quit questions) | S10l (CI run 46851446070; on screen: L43) |
| Fader groups, VCAs and the transport bar (README 439-456) | by hand, open: M1–M7, M42 (the steps themselves: the plan groups-vcas-transport row below) | |
| Hand checks from the plan's reviews | by hand, open: M42 (the saved mixer size was the Swift app's) | |
| Small fixes (README 457-464) | 457: `a_vca_only_lane_is_not_a_track`; 458: `a_vcas_lane_never_says_vca_twice`, `gpui_groups_and_vcas_over_the_channel` (by screen reader: 27.2); 459: `a_read_only_parameter_is_shown_but_not_editable` (a real one by hand: M42); 460: S10i (`the_destination_editor_edits_the_name_port_and_channel`, `gpui_destinations_over_the_channel`; on screen: M34); 461: `typed_trims_snap_to_zero_crossings` (the drag by hand: M31); 462: `dont_save_while_recording_leaves_the_file_as_it_was`, `quit_asks_when_only_the_session_knows_it_is_unsaved`; 463: `a_clean_song_that_is_recording_has_unsaved_changes`, `has_unsaved_changes_reads_the_session`; 464: `the_quit_question_names_the_songs_saved_after_their_pass`, `a_save_while_recording_saves_the_take_after_stop` (462–464 on screen: `controller-checks.md` 7b) | the tests named (CI run 47016753646) |
| Inputs, meters, waveforms and markers (GPUI slice 8c) | by eye, open: `controller-checks.md` 8c (its boxes are not ticked) | |

### `app/README.md` headings

| Heading | Mac | Linux |
|---|---|---|
| Plugins (plan 3c) | S10a (browser, inserts, EQ, Manager, launch scan, control verbs) | S10a (CI run 46060100604) |
| Editors (plan 4a) | 21–27, 32 and 34: S3–S10k (26's Light menu and 27's Blocks menu: `gpui_arrangement_blocks_and_light_menus`; on screen: M36); 22's Follow and 23's snap: S10q (`follow_off_leaves_the_view`, `the_ruler_snaps_its_range_and_its_click`; on screen: M42); 29–31: S10m (`gpui_references_open_back_make_and_flatten`; on screen: M38); 28 and 30's sidebar half: S10n (`gpui_the_sequences_pane_makes_renames_and_deletes`; on screen: M39); 33 by hand: M42; 35: 27.2. S10r: a block drag ends only its own gesture and sequence (`a_late_release_never_ends_another_gesture`, `a_block_drag_ends_when_another_sequence_is_shown`, `a_move_on_another_sequence_drops_the_drag`, `escape_leaves_another_views_gesture` (app `block_drag.rs`); `escape_on_a_block_drag_leaves_another_gesture`, `escape_in_the_arrangement_leaves_another_views_pending_end` (GPUI `arrangement.rs`)); a held Escape acts once (`a_held_escape_does_nothing_more`; not under X11, see "Linux gaps"); 29–31's reference row opens its sequence on a double-click and on ⌘↓ (`opening_a_reference_opens_its_sequence`; `a_double_click_on_a_reference_row_opens_its_sequence`, `command_down_opens_the_reference_row`, `command_down_in_an_open_cell_leaves_the_edit_alone` (GPUI `list.rs`)); 28's rename commits when the view changes, a row click on the shown sequence keeps the Back trail, Escape closes the Sequences menus (`a_pane_change_commits_the_sequence_rename`, `a_click_on_the_shown_sequence_keeps_the_back_trail`, `escape_closes_the_sequences_menus`, `a_pane_change_closes_the_row_menu`); Escape closes a strip's own menus (`escape_closes_every_strip_menu`, `escape_closes_the_group_tag_and_vca_menus`); by hand: M47 | S10k (CI run 46800483293; on screen: L42), S10m (CI run 46862644538; on screen: L44), S10n (CI run 46920014944; on screen: L45); S10q (CI run 47016753646; on screen: L48) |
| Piano roll (plan 4b) | S10o (44: `gpui_the_region_strip_mutes_solos_and_selects`; the drag and the Audio toggle: `piano_roll` tests; on screen: M40; 45, the Expression pane: S10p (45 and 48's pane: `gpui_the_expression_pane_draws_and_changes_kind`; a stroke: `gpui_drags_over_the_channel` (S10q); the eraser, Escape and the Expression toggle: `piano_roll` tests; on screen: M41)) | S10o (CI run 46906970654; on screen: L46); S10p (CI run 46955401009; on screen: L47); S10q (CI run 47016753646) |
| List editor and Select and Modify (plan 4c) | S4 (List editor), S10b (Select and Modify), S10c (Strip Chart Line and Automation Target: `gpui_modify_strip_chart_line_sets_velocities`) | S4, S10b (CI run 46095836737), S10c (CI run 46121632090) |
| Strip Chart and automation (plan 4d) | S10c (Strip Chart, Controllers pane, automation rows in the list, the panel's Strip Chart Line and Automation Target; torn-off windows: S10e; on screen: M28) | S10c (CI run 46121632090; on screen: L34) |
| Control channel (plan CC) | S10q (81–84 and 86: `cli` tests, core-control's `protocol` and `server` tests, `gpui_demo_play_screenshot_stop`, `gpui_click_play_and_press_space`, `gpui_demo_plays_saves_and_reopens`; 85: `gpui_drags_over_the_channel`; 85's screen-reader half: 27.2) | S10q (CI run 47016753646) |
| Drum grid (plan 4e) | S10d (Drum Grid, bar, row headers, Drum menu; torn-off windows: S10e; on screen: M29) | S10d (CI run 46143767072; on screen: L35) |
| Keys and step entry (plan 4f) | 99–105, 107–108: S4–S9c (`gpui_keys_drive_step_entry_and_locators`; `step_keys`, `step_entry` and `settings_keys` tests); 106: S10n (`gpui_keyboard_slots_play_and_enter_references`; on screen: M39); keypad twins: known gap; a played MIDI keyboard did not reach Step Entry before S10r: next row | S10n (CI run 46920014944; on screen: L45) |
| Step entry from a played MIDI keyboard (plan 4f; Swift's `NoteInputHub`) | S10r (`note_input_hub.rs` tests: `note_input_goes_only_to_listening_documents`, `notes_go_only_to_the_focused_document`, `played_notes_go_to_step_entry`, `a_failed_note_input_start_backs_off`, `a_held_note_is_let_go_when_the_notes_go_elsewhere`, `a_start_runs_apart_from_the_poll` and ten more; `step_entry_hears_the_played_keyboard` (GPUI `step_keys.rs`); no e2e, since `midi.inject` does not feed `NoteInput`; the List editor's MIDI In is a backlog row; on a real keyboard: M47) | S10r (CI run 47424122067) |
| Audio playback (plan 5a) | S7 (import, formats, convert), S10j (`gpui_audio_import_plays_and_reports_media` complete; by hand: M35) | S10j (CI run 46766261639); other rates and formats: H4 (CI run 47241944906) |
| Regions in the editors (plan 5b) | 118: S8c (the arrangement: `an_audio_regions_waveform_goes_from_pending_to_ready`), S10o (the strip: `the_strip_draws_ready_waveforms_without_more_reads`; on screen: M40); 119–120: S10q (`gpui_drags_over_the_channel`, `a_corner_drag_is_one_fade_in_step`, `a_top_edge_drag_changes_the_gain`, `an_option_click_on_the_top_edge_resets_the_gain`, `a_right_click_in_a_fade_opens_its_shapes`, and on the strip `the_strips_top_edge_drags_the_gain`, `the_strips_fade_menu_opens_at_its_fade`; on screen: M42); 121: S10g (the Region menu); 122: S10k (the arrangement), S10q (the strip: `a_file_dropped_on_the_strip_lands_on_its_track`; by hand: M42); 123–125, 127–128: S10j (the Media Pool, relink and retention; by hand: M35); 126: `save_as_carries_the_overviews_and_a_damaged_one_is_rebuilt`; 128's screen-reader half: 27.2 | S10g (CI run 46621383497), S10j (CI run 46766261639), S10k (CI run 46800483293), S10o (CI run 46906970654; on screen: L46); S10q (CI run 47016753646; on screen: L48) |
| Recording (plan 5c) | 130 in a new song stopped after a bar (the owner's test of 2026-12-02): fixed in PR #36 (01ac6a75, a038fffb, 1e528758; tests in the first row of "Found in the owner's first hands-on test"); by hand, still open: M46 and L53. The rest: S8a, S8c (`gpui_records_audio_loop_takes_and_midi`, `gpui_record_recover_trash_over_the_channel`, `gpui_arms_meters_counts_in_and_draws_the_take`; hardware by hand: M8–M16, M42). S10r: the rescue of recordings an untitled project lost in a crash, told at launch (`launch_recovery.rs` tests, `gpui_rescues_an_untitled_recording_after_a_crash`; core `orphaned_untitled.rs` and `record.rs` tests; by hand: M47). It differs from Swift on purpose (Ruling 1): the files go to `<support folder>/Recovered Recordings`, not to the Trash, and a discarded untitled take goes to the Trash (`trash_xdg`: L54 on Linux) | S8a, S8c and PR #36 (CI run 47071821533; by hand: L53) |
| Synth tracking (plan 5c-2) | S10h, S10i (140–142 by e2e; the sheets: `destination_sheets`; 143 by hand: M34) | S10h (CI run 46699195908) |
| Record UI and monitoring (plans 5d-1 and 5d-2) | 144–154, 158's label, 167 and 172: S8a–S9a (`gpui_arms_meters_counts_in_and_draws_the_take`; `record_popover`, `lane_inputs`, `tracks` and `settings_window` tests); 155–157: S10i; 149 and 159 by hand: M42; 144 and 145 in a new song: fixed in PR #36, as Recording (plan 5c); 147's picker when it is longer than the window: fixed in PR #36 (17148bbf; by hand: M46, L53) | S10i (CI run 46748417401); PR #36 (CI run 47071821533; by hand: L53) |
| Automation recording, the engine (plan 5e-1) | S6a (`gpui_touch_writes_a_fader_over_the_channel`; `core-ffi/tests/autowrite.rs`; `suspend_automation_runs_from_its_menu_item`; 163–165 by hand: M42) | S6a (CI run 47016753646) |
| Automation recording, the UI (plan 5e-2) | S6a, S9a, S10c (`the_automation_menu_sets_the_strips_mode`, `selection_reaches_the_core`, `modes_are_set_per_strip_and_for_all`, `rings_follow_the_cores_touched_targets`, `a_fader_drag_is_a_gesture_on_the_core`, `a_key_nudge_is_one_gesture`, `mode_commands_set_the_selected_strips`, `the_automation_tab_shows_swifts_rows`, `a_parameter_drag_is_heard_and_committed_once`, `the_monitor_button_has_its_tooltip`; 168's red preview and fader row: `the_preview_shows_only_while_its_target_is_written`, `an_automation_lane_opens_on_its_target`; by hand: M42) | S6a, S9a, S10c (CI run 47016753646) |
| Control surfaces and MIDI learn (plan 5f-1) | complete (S9d); S10r: learned commands and controls with no surface listen after a launch (`learned_commands_alone_make_the_transport_at_launch`, `learned_controls_alone_make_the_transport`, `an_unfocused_sessions_controls_make_it_too`; by hand: M47) | S9d (offline transport); H3 (live ports: `seq_live` and Task 9's live check on the box; on screen: L58) |
| Bounce and export (plan 5f-2) | S7a (the sheet: `bounce` tests in vizdaw-gpui and vizdaw-app; `core-ffi/tests/bounce.rs`, `core-engine/tests/bounce.rs`, `core-media/tests/export.rs`; `gpui_bounces_the_demo_and_checks_the_file`; by ear: M42) | S7a (CI run 47016753646) |
| External sample editor (plan 5f-3) | S10g (watcher, model, menu, chooser, stub e2e; on screen: M32) | S10g (CI run 46977203173; on screen: L38); edits at another rate: H4 (CI run 47241944906) |
| Host-integration keyboards (plan 5f-4) | S9d (the keyboard over the channel; on screen: M24) | S9d (the keyboard over the channel) |
| Window, main views and panes (plan 7a) | 199–206: S6a–S10n (`gpui_window_views_and_panes_over_the_channel`; `panes` tests; 203's Inspector and 204's Inspector view: S10m (`gpui_the_midi_fx_section_and_the_inspector_name_the_destination`); 204's Sequences view: S10n (`gpui_the_sequences_pane_makes_renames_and_deletes`); 204's Media Pool view: S10j; 205's Plug-ins view: `the_plugins_pane_browses_and_a_pick_goes_on_the_target_strip`) | S10j (CI run 46766261639), S10m (CI run 46862644538), S10n (CI run 46920014944) |
| Themes and the channel strip (plan 7b) | 210–211's region colours and 215's Console look: S10t (the rows below); 216's user themes (deferred by the owner, 2026-12-01). 216's no-brand check: S10s (`a_plain_build_has_the_mit_icons`, and the icon tests, which run in plain builds; by eye, still open: M44). 207–209 and 212–214: S9b, S10a (`gpui_themes_and_the_strip_over_the_channel`; `theme_tokens`, `theme_chrome`, `channel_strip` and `mixer_slots` tests; 214's older build: Swift only) | |
| Themes: hairlines (plan 10t) | S10t (`a_hairline_keeps_its_alpha`, `a_hairline_given_its_own_alpha_replaces_the_tokens`, `no_file_drops_the_separators_alpha`; by eye: M45) | S10t (CI run 47372705322) |
| Themes: faders and knobs (plan 10t) | S10t (`consoles_cap_is_ridged_and_shaded`, `a_fader_keeps_to_its_budget`, `console_knobs_are_knurled_with_a_coloured_cap`, `a_knob_keeps_to_its_budget`, `the_knurls_draw`, `the_indicator_is_a_capsule`, `a_number_box_is_a_readout`; `consoles_caps_are_shaded` and `consoles_pan_cap_is_yellow` in `mixer_pixels`; by eye: M45) | S10t (CI run 47372705322) |
| Themes: panels and bands (plan 10t) | S10t (`consoles_panel_is_a_gradient`, `a_panel_keeps_to_its_budget`, `midi_strips_have_their_bands_and_vcas_none`, `strip_text_reads_on_every_surface_under_it`, `every_strip_control_is_reachable_in_every_theme`, `a_solo_muted_strip_is_dimmed_in_every_theme`, `a_dimmed_legend_stands_apart_from_a_playing_one`; `consoles_strip_has_bands` in `mixer_pixels`; by eye: M45) | S10t (CI run 47372705322) |
| Themes: legends (plan 10t) | S10t (`strip_legends_are_drawn_in_the_themes_case`, `the_tree_is_the_same_in_every_theme`, `headings_follow_the_theme`, `no_strip_draws_a_typed_legend`, `track_headers_take_the_type_scale`, `gpui_every_theme_keeps_the_mixers_names`; by eye: M45) | S10t (CI run 47372705322) |
| Themes: readouts (plan 10t) | S10t (`the_readouts_read_in_every_theme`, `each_readout_has_its_own_edge`, `the_widest_readout_fits_in_every_theme`, `a_chosen_button_stands_out_in_every_theme`, `a_disabled_chosen_button_still_shows_it_is_chosen`; by eye: M45) | S10t (CI run 47372705322) |
| Themes: region colours (plan 10t) | S10t (`a_region_takes_its_tracks_colour`, `waveforms_show_on_every_tint`, `tints_show_with_colour_bars_off`; by eye: M45) | S10t (CI run 47372705322) |
| Audio editor (plan 7c) | S10f (bar, canvas, handles, typed boxes, Normalize, zoom, ⌘5, `state.get audio_editor`; on screen: M31) | S10f (CI run 46571354712; on screen: L37) |
| Clean-up (plan 7d) | S10m (226's Write hold: `gpui_a_held_fast_forward_key_lands_one_write_pass`; 232's inspector fade: `inspector` tests; the rest by hand: M38) | S10m (CI run 46862644538; on screen: L44) |
| Tracks (plan tracks) | S10h (step 234's routing row; the rest: owner's check M33) | S10h (CI run 46699195908) |
| MIDI input effects (plan 5g-1) | S10h (`lane.set_input_fx` on the channel only; the section: S10m (`midi_fx_section` tests)); the settings and the reorder: S10r (238's popover and 244: `each_effect_shows_its_controls`, `a_picker_edits_once_and_closes`, `steppers_stop_at_their_ends`, `a_gate_drag_is_one_edit_at_its_end`, `escape_during_a_slider_drag_is_one_edit`, `chord_intervals_step_add_and_remove`, `a_held_gate_never_lands_on_the_other_arpeggiator` (GPUI `midi_fx_settings.rs`); `a_slider_drag_is_one_edit_at_its_end`, `reorder_is_one_edit_and_the_selection_follows`, `a_draft_never_lands_on_the_other_of_two_alike_effects` (app `input_fx.rs`); 241's drag: `dragging_an_effect_moves_it_in_one_step`, `an_effect_dropped_where_it_was_moves_nothing`, `a_chain_changed_mid_drag_moves_nothing` (`mixer_midi.rs`), `gpui_reorders_midi_effects_by_a_drag`; Escape: `escape_closes_the_midi_fx_popover`); 239–243 by ear, and the popover in each of the six themes: M47 | S10h (CI run 46699195908), S10m (CI run 46862644538) |
| MIDI strips (plan 5g-1b) | S10m (245's MIDI FX section: `gpui_the_midi_fx_section_and_the_inspector_name_the_destination`; the rest S6b). S10r: the left pane's strip name is the "Destination of ‹track›" menu again, with the header picker's whole list (`the_left_strips_name_is_its_tracks_destination_menu`, `a_pick_in_the_left_strip_sets_the_destination`, `the_strips_destination_pick_stays_with_its_track`, `the_mixers_midi_strips_have_no_menu`, `escape_closes_the_destination_menu` (GPUI `channel_strip.rs`); `gpui_the_left_strip_sets_the_destination`; on screen: M47) | S10m (CI run 46862644538) |
| MPE input and output (plan 5g-2) | S10h (251, and 252's menu half; by ear: M33), S10q (`gpui_records_mpe_as_per_note_expression`) | S10h (CI run 46699195908); S10q (CI run 47016753646) |
| MIDI files (plan 6a) | S7c (sheets), S10k (`gpui_midi_files_round_trip_over_the_channel`; 260: the drop, `file_drop` tests; by hand: M36; 261: S10q (`open_files` tests; by hand: M42); 266: S10m (`gpui_the_inspector_renames_a_region`)) | S10k (CI run 46800483293; on screen: L42), S10m (CI run 46862644538); S10q (CI run 47016753646; on screen: L48) |
| Export for another DAW (plan 6b) | S7c (sheets), S10k (`gpui_exports_for_another_daw_over_the_channel`; 273's drop then export: `drop_import` tests; by hand: M36, M18) | S10k (CI run 46800483293; on screen: L42) |
| Crossfades (plan 6c) | S10f (the Audio Editor's Crossfade box, shape and X handle); S10g (Region › Crossfade and Remove Crossfade, `region.crossfade`, `region.remove_crossfade`, `gpui_crossfades_over_the_channel`); S10q (the arrangement's X and its menu: `the_x_drag_is_one_crossfade_step`, `escape_during_the_x_drag_edits_nothing`, `the_xs_menu_adds_remove_crossfade`; on screen: M42) | S10f (CI run 46571354712); S10g (CI run 46621383497); S10q (CI run 47016753646; on screen: L48) |
| DAWproject (plan 6d) | S7c (sheets), S10k (`gpui_dawproject_round_trip_over_the_channel`; by hand: M36, M18; 287: S10q (`open_files` tests; by hand: M42)) | S10k (CI run 46800483293; on screen: L42); S10q (CI run 47016753646; on screen: L48) |
| DAWproject merge (plan 6e) | S7c (sheets), S10k (`gpui_dawproject_merge_over_the_channel`, and AAF 300–309: `gpui_aaf_round_trip_over_the_channel`; by hand: M36; 297 and 308: S10q (`open_files` tests; by hand: M42)) | S10k (CI run 46800483293; on screen: L42); S10q (CI run 47016753646; on screen: L48) |
| Fader groups, VCAs and the transport bar (plan groups-vcas-transport) | S6b, S8b, S9c (`gpui_groups_and_vcas_over_the_channel`, `gpui_transport_bar_click_and_command_buttons`; `core-ffi/tests/groups.rs`, `vcas.rs`, `click.rs`; `mixer_groups`, `mixer_vca`, `customize_sheet` and `transport` tests; 447: `core-io/tests/dawproject_export.rs`, `dawproject_round_trip.rs`; by hand: M1–M6, M42) | S6b, S8b, S9c (CI run 47016753646) |
| Small fixes on `next` (after the beta) | as Small fixes (README 457-464) above | S10i (CI run 46748417401) |

## e2e

The 44 tests in `crates/vizctl/tests/e2e.rs`; each must pass against the GPUI
app (they need a window server and `VIZDAW_E2E_APP`).

| Test | Mac | Linux |
|---|---|---|
| demo_play_screenshot_stop | S3, S4 (List step restored) | S3, S4 (List step restored) |
| click_play_and_press_space | S3 | S3 |
| drum_grid_paints_and_erases_by_element | S10d (`gpui_drum_grid_paints_and_erases_by_element`, docked pane) | S10d (CI run 46143767072) |
| keys_drive_step_entry_locators_and_bindings | S4, S8a, S9c (bindings half: `gpui_keys_drive_step_entry_and_locators`) | S4, S8a, S9c (CI run 45876230282) |
| audio_import_plays_and_reports_media | S10j (`gpui_audio_import_plays_and_reports_media`, every step) | S10j (CI run 46766261639), H4 (CI run 47241944906) |
| regions_normalize_relink_and_trash | S10g (Normalize half: `gpui_regions_normalize_and_fade_to_cursor`), S10j (relink, trash and the Media Pool: `gpui_relinks_imported_media`) | S10g (CI run 46621383497), S10j (CI run 46766261639) |
| records_audio_loop_takes_and_midi | S8a (`gpui_records_audio_loop_takes_and_midi`; `record.recover`: `gpui_record_recover_trash_over_the_channel`) | S8a (offline device, fake input), S10r (Trash: the same test now asserts the move into `VIZDAW_TRASH_DIR`; `trash_xdg` by unit tests and L54; CI run 47424122067) |
| tracks_the_fake_synth | S10i (`gpui_tracks_the_fake_synth`) | S10i (CI run 46748417401) |
| arms_meters_counts_in_and_draws_the_take | S8c, S9a (`gpui_arms_meters_counts_in_and_draws_the_take`, with the `audio.set` steps) | S8c, S9a (offline device, fake input, with the `audio.set` steps; CI run 45743593726) |
| touch_writes_a_fader_over_the_channel | S6a (mixer parts) | S6a (mixer parts) |
| drives_a_fader_and_a_button_from_an_mcu | S9d (`gpui_drives_a_fader_and_a_button_from_an_mcu`) | S9d (CI 45941286835; the no-document step is Mac-only: GPUI quits on the last window close on Linux) |
| drives_the_mixer_from_a_kontrol_mk3 | S9d (`gpui_drives_the_mixer_from_a_kontrol_mk3`) | S9d (CI run 45941286835) |
| midi_learn_over_the_channel | S9d (`gpui_midi_learn_over_the_channel`) | S9d (CI run 45941286835) |
| a_damaged_surfaces_file_is_kept_aside | S9d (`gpui_a_damaged_surfaces_file_is_kept_aside`) | S9d (CI run 45941286835) |
| bounces_the_demo_and_checks_the_file | S7a (`gpui_bounces_the_demo_and_checks_the_file`) | S7a (CI run 47016753646) |
| edits_a_region_through_the_stub_editor | S10g (`gpui_edits_a_region_through_the_stub_editor`) | S10g (CI run 46977203173), H4 (CI run 47241944906) |
| window_views_and_panes_over_the_channel | S6a (views, panes and the mixer window), S8c (markers step) | S6a (views via ui.view_*; ⌃2 is ⌘2 on Linux), S8c (markers step) |
| themes_and_the_strip_over_the_channel | S9b (`gpui_themes_and_the_strip_over_the_channel`; all steps ported) | S9b (CI run 45762262336) |
| edits_a_region_in_the_audio_editor | S10f (`gpui_edits_a_region_in_the_audio_editor`; every step; the gain drag: S10q) | S10f (CI run 46571354712); S10q (CI run 47016753646) |
| transport_jumps_readouts_and_fields_over_the_channel | S3 (steps 0–6), S8b (step 7) | S3 (steps 0–6); step 7 S8b |
| new_project_tracks_over_the_channel | S3 (passed with the screen locked once the channel draws a fresh frame) | S2 |
| loop_wraps_at_the_end | S3 | S3 |
| arpeggiates_an_injected_chord_while_recording | S8a | S8a |
| midi_mix_reaches_state_get | S6b | S6b |
| records_mpe_as_per_note_expression | S10q (`gpui_records_mpe_as_per_note_expression`) | S10q (CI run 47016753646) |
| midi_files_round_trip_over_the_channel | S10k (`gpui_midi_files_round_trip_over_the_channel`, every Swift step) | S10k (CI run 46800483293) |
| exports_for_another_daw_over_the_channel | S10k (`gpui_exports_for_another_daw_over_the_channel`, every Swift step) | S10k (CI run 46977203173) |
| crossfades_over_the_channel | S10g (`gpui_crossfades_over_the_channel`) | S10g (CI run 46621383497) |
| dawproject_round_trip_over_the_channel | S10k (`gpui_dawproject_round_trip_over_the_channel`, every Swift step) | S10k (CI run 46800483293) |
| aaf_round_trip_over_the_channel | S10k (`gpui_aaf_round_trip_over_the_channel`, every Swift step) | S10k (CI run 46800483293) |
| dawproject_merge_over_the_channel | S10k (`gpui_dawproject_merge_over_the_channel`, every Swift step) | S10k (CI run 46800483293) |
| multiq_install_and_switch_over_the_channel | S9c (`gpui_multiq_install_and_switch_over_the_channel`) | S9c (unavailable branch, CI run 45876230282) |
| default_eq_and_new_bus_over_the_channel | S6b, S9c (default-EQ steps in `gpui_new_bus_and_sends_over_the_channel`) | S6b, S9c (CI run 45876230282) |
| takes_and_layered_midi_loop_over_the_channel | S10h (`gpui_takes_and_layered_midi_loop_over_the_channel`; the header menu's Takes by UI) | S10h (CI run 46699195908) |
| co_producer_over_mcp | S10l (`gpui_co_producer_over_mcp`) | S10l (CI run 46851446070) |
| co_producer_librarian_over_mcp | not ported (owner ruling, slice 10l) | |
| co_producer_approval_over_mcp | S10l (`gpui_co_producer_approval_over_mcp`) | S10l (CI run 46851446070) |
| co_producer_chores_over_mcp | not ported (owner ruling, slice 10l) | |
| co_producer_mixer_over_mcp | not ported (owner ruling, slice 10l) | |
| co_producer_creative_over_mcp | not ported (owner ruling, slice 10l) | |
| release_fixes_over_the_channel | not ported (owner ruling, slice 10l) | |
| co_producer_time_over_mcp | S10l (`gpui_co_producer_time_over_mcp`) | S10l (CI run 46851446070) |
| co_producer_import_midi_is_refused | not ported (owner ruling, slice 10l) | |
| control_close_of_a_dirty_song_does_not_prompt | S2 | S2 |
| app_quit_refuses_while_a_song_is_unsaved | S2 | S2 |
| groups_vcas_and_transport_bar_over_the_channel | S6a + S6b (strips, groups and VCAs), S8b (the bar part: `gpui_transport_bar_click_and_command_buttons`) | partial S6a; the bar part S8b |
| the_keyboard_follows_the_arrangement_and_refuses_its_main_port | S88 (new: Swift had none; `gpui_the_keyboard_follows_the_arrangement_and_refuses_its_main_port`; on screen: M51) || S88 (CI run 47550336772; on screen: L64) |
| loops_a_set_range_over_the_channel | S88 (new: Swift had none; `gpui_loops_a_set_range_over_the_channel`; on screen: M52) || S88 (CI run 47550336772) |
| the_loop_brace_drags_on_the_ruler | S88 (new: Swift had none; `gpui_the_loop_brace_drags_on_the_ruler`; on screen: M52) || S88 (CI run 47550336772) |
| inserts_tempo_and_meter_changes_at_the_playhead | S88 (new: Swift had none; `gpui_inserts_tempo_and_meter_changes_at_the_playhead`; on screen: M52) || S88 (CI run 47550336772) |

## Found in the owner's first hands-on test (2026-12-02)

These contradict rows that tests or earlier looks had passed. The recording,
menu, scan, MIDI port, plug-in and bar findings are fixed and merged (PR #36,
CI run 47071821533 on macOS and Linux). Nobody has looked at the fixes by
hand yet: M46 and L53 stay open. The icons are fixed in slice 10s (PR #38;
by eye, still open: M44 and L51). The theme row stays open (plan
10t).

| Finding | Rows it touches | Where |
|---|---|---|
| Recording into a new song stopped after a bar | Recording (plan 5c) 130; Record UI 144–145 | Fixed in PR #36: 01ac6a75 (a pass without a loop goes on past a derived length until Stop), a038fffb and 1e528758 (Record is refused, with the reason, where a locked length or a punch would drop the whole take), 81d47883 (the wording). Tests: `recording_into_an_empty_song_goes_on_until_stop`, `an_audio_pass_into_an_empty_song_goes_on_until_stop`, `a_loop_pass_on_a_derived_length_keeps_its_loop`, `a_pass_that_a_locked_length_would_drop_is_refused`, `a_pass_behind_its_punch_is_refused_on_a_derived_length_too` (core-ffi `record.rs`), `a_refused_surface_record_says_why_in_the_status_line`, and the e2e `gpui_records_midi_into_a_new_song_past_its_first_bar` |
| A menu longer than the window can't be scrolled | Record UI 147; every long menu and picker | Fixed in PR #36: 17148bbf (one shared pop-up list, limited to the window, scrolls and opens at the current row). Tests: `a_long_cascade_scrolls_at_each_level`, `a_long_port_menu_fits_the_window_and_scrolls`, `a_long_input_picker_scrolls_and_the_channel_reaches_every_item` |
| Add Surface filled in the ports of other devices when the keyboard was not found | Surfaces (Settings › Surfaces, Add Surface) | Fixed in PR #36: 17148bbf (a side with no keyboard port found stays empty, "Choose a port"). Test: `a_keyboard_that_is_not_found_gets_no_other_devices_ports` |
| A plug-in that crashed the scanner showed the system's crash window and left a crash report | Plug-in scan; Plugin Manager | Fixed in PR #36: 67800515 (the scanner catches the crash signals and exits with a status of its own; the plug-in is blocklisted as before), 621fa95d (tests; the scan limits are 15 s). Tests: `every_kind_of_crash_gives_its_signal`, `a_crash_is_not_a_death_by_signal_for_the_system` (`vizdaw-scan`), and two in core-host's `scan.rs`. The crash-report half of the test runs only where the Mac has a report folder |
| MIDI ports with short names (for example "MIDI" or "DAW") were missing from Add Surface and the pickers | Surfaces; track inputs; MIDI destinations; learned controls | Fixed in PR #36: 64e6f241 (ports go by their full names; a saved short name still connects when one port has it), 00724c31 (Record says when a saved short name is shared, and refuses when no armed track could record), 76050169 and e75c3c30 (a port that appears or becomes unique during or after a pass keeps its track). Tests: `core-engine/tests/ports.rs`, `core-ffi/tests/shared_ports.rs`, `the_destination_editor_knows_a_short_named_port`. macOS only: Linux has no MIDI port names until host track H3 |
| Plug-ins with one name in AU, CLAP and VST3 could not be told apart | Plug-ins (instrument menu, plug-in browser, Plugins pane, Settings › Plug-ins); Plugin Manager | Fixed in PR #36: 5ee46488 (a folder per format in the instrument menu, the effect browser and the Settings EQ picker; the slot's hover help names the format), d27ba83c (Settings › Plug-ins switches a format off: hidden, not scanned, songs keep loading), 6b707053 and ee5f68d6 (a switch during a scan loses no entry and cancels no other format's scan). Tests: `one_name_in_two_formats_is_told_apart_in_the_instrument_menu`, `the_instrument_menu_has_a_folder_per_format`, `a_format_that_is_off_is_hidden_and_not_scanned_but_still_loads`, `a_format_switched_off_during_a_scan_loses_no_entry`, and the e2e `gpui_plugins_are_picked_from_their_formats_folders` and `gpui_a_format_switched_off_is_not_offered_or_scanned_but_still_loads` |
| A double-click on Tempo or Sig did nothing | The transport bar's fields | Fixed in PR #36: fac0aaef (the field opens in place and changes the entry in effect at the playhead, one undo step; refused while recording), 6d1a7aa1 (a field left open changes only the entry it was opened on). Tests: `a_double_click_on_tempo_and_sig_edits_them_in_place`, `the_tempo_field_changes_the_point_in_effect_at_the_playhead`, `each_readout_edit_is_one_undo_step_of_the_lists_name`, `a_readout_changes_only_the_entry_it_was_opened_on`, and the e2e `gpui_edits_the_tempo_and_signature_on_the_bar` |
| The app draws almost none of the icons the Swift app drew | every row ticked here that shows an icon (buttons, banners, sheets, Settings tabs) | Fixed in slice 10s (PR #38, 292a1cd2..9dbdd9fd): the rows of "Icons (missed by the parity audits; slice 10s)", with their tests, among them `no_source_file_draws_a_stand_in_glyph` and the e2e `gpui_draws_the_icons_over_the_channel`. Linux: CI run 47136231092 |
| Console and the other themes lost their drawing style | Themes and the channel strip (plan 7b); Settings: Appearance; the six-theme looks in `manual-checks.md` | Fixed in slice 10t (the rows under "Themes and the channel strip"); by eye: M45 and L52, still open |

By eye and by hand: M46 (Mac) and L53 (Linux) in `manual-checks.md`; the
icons: M44 and L51.

## Linux gaps

Known gaps from the design's section 2a. Each has an answer; no gap is left
unknown.

| Gap | Answer | Status |
|---|---|---|
| The bundled default EQ is AU-only | A CLAP build of it, or a built-in EQ default on Linux | Closed (slice H5). `scripts/build-multiq.sh` builds Multi-Q as a CLAP on Linux (x86_64, from the Mac's pins); a new audio channel gets it, a song saved on the Mac loads its state here (`a_mac_state_loads_here`), and L62 is the owner's check. "Install Multi-Q for other apps" stays an AU feature and is unavailable on Linux. (H5: CI run 47358415311) |
| The Built-in Synth is the system's on the Mac | A General MIDI SoundFont player on Linux: the Fluid (R3) GM font (MIT, fetched by `scripts/fetch-soundfont.sh`) played by a vendored copy of a Rust SoundFont player (`core-synth`) | Closed (slice H5), sounds differ from the Mac's. The player ignores channel and poly pressure and the font's modulators, so velocity and brightness follow the standard curves only; the fallback player, or our own handling, comes in 27.x. L61 is the owner's ear check (H5: CI run 47358415311). Live playing on Linux (slice H3) uses the same player: the sinks call `core_synth::instrument` |
| Co-Producer approvals are stored in the Mac Keychain | The Secret Service password store on Linux | |
| AU inserts in Mac projects | Shown as placeholders that keep their settings (design section 10); no automatic swap; the GPUI app keeps this: AU inserts stay placeholders (the core's behaviour) | |
| `ui.screenshot` of a native Wayland window (the GPUI pin has no offscreen render off macOS) | X11 `GetImage` of the window (XWayland, Xvfb); a native Wayland window answers `unavailable` "Screenshots need an X11 window on Linux." until GPUI or the compositor gives a capture | |
| Keypad − and + as Rewind and Fast Forward keys, and step entry's keypad twins (Keypad1–6 note values, Keypad. Dotted, Keypad/ Triplet, Keypad+ Tie, Keypad0 Rest) (GPUI at the pin does not tell keypad keys from main keys; Mac too) | The ⇧, and ⇧. keys and the buttons; the number row and `.`, `/`, `=` for step entry (with "reserve number row" on, the note values and Rest have no key: the Step menu and the channel); the control channel's `keypad_minus`/`keypad_plus` work. Closes when GPUI reports the keypad | |
| Media import on Linux: it read only WAV and VizDAW CAF at the project's sample rate | Host track H4: a resampler, and the other formats (Symphonia, and VizDAW's own AIFF reader) | Closed (slice H4, PR #39, CI run 47241944906). Linux reads WAV (8 to 64-bit, RF64), AIFF and AIFF-C, FLAC, MP3 and M4A (AAC-LC or ALAC) and converts sample rates on import, format change and bounce. Still refused: compressed WAV, a CAF VizDAW didn't write, HE-AAC, a raw `.aac` file (no M4A box around it), an M4A with more than 2 channels |
| Live audio/MIDI input on Linux (input device list and channel names, duplex PipeWire input, ALSA MIDI input; step entry from a played keyboard: its hub is S10r's, the Linux ports are H3's) | Host track H3: live audio through PipeWire 0.3.65 or later (opened at run time, the system's rate and buffer followed), MIDI through the ALSA sequencer, workers made real time by the audio group's limits or by rtkit; the input list and channel names, duplex input and recording, step entry from a played keyboard (`NoteInput` listens through the ALSA listener). Without PipeWire the app says so ("No live audio…") and `VIZDAW_AUDIO=offline` stays the way to run without it | Closed in code (slice H3); proofs: `pipewire_live`, `seq_live`, `rt_live` and core-ffi `live_pipewire` on the Linux box against a private PipeWire daemon, the live e2e `gpui_live_plays_records_and_lists_devices`, `gpui_live_survives_the_daemon_going` and `gpui_starts_without_pipewire`. CI run 47482915727 (PR #43). By hand: L55–L57 (the device, recording, MIDI). Left (backlog): live audio without PipeWire, PipeWire MIDI ports, MIDI clock and MTC, and the rows under "Host track H3: review leftovers" |
| Move to Trash for recovered recordings (`record.recover action: trash`, and Recovered Recordings' Move to Trash) | Closed (slice 10r, Task 13; CI run 47424122067; by hand: L54). Linux has a Trash by the desktop's trash specification (`core-ffi/src/trash_xdg.rs`): the home Trash on the file's own disk, that disk's `.Trash/<uid>` or `.Trash-<uid>` on another, a copy into the home Trash when neither can be used (and for a file on the temp disk). Nothing is replaced and a failed move keeps the file; `gpui_record_recover_trash_over_the_channel` asserts the move into `VIZDAW_TRASH_DIR` on Linux (through `retention::move_to`) as on the Mac; the XDG Trash code (`trash_xdg`) is checked by its unit tests and by hand in L54. The launch rescue needs no Trash: it moves files to `Recovered Recordings`. Left (backlog): a folder on another disk with no usable disk Trash is refused with its reason; the Faults-line check of a refused move is in the fake-based tests only | |
| Control-surface MIDI ports on Linux (Settings › Surfaces lists no ports; a unit added stays Disconnected) | Host track H3 (ALSA sequencer ports): Add Surface lists the sequencer's ports by their full names, a unit added connects to its ports | Closed in code (slice H3): `seq_live` for the sequencer, a live check of the surfaces on the box. CI run 47482915727 (PR #43). By hand: L58 (an MCU or HUI unit and the host-integration keyboard; what `aconnect -l` prints for its "DAW" port) |
| A file opened from the file manager doesn't go to a VizDAW already running | Each opened file starts a VizDAW of its own (slice 10q Ruling 3); the hand-over has a backlog row | Accepted for 27.1.0 (controller; the owner was told on 2026-12-02 and has not objected) |
| A `.vizdaw` project doesn't open with a double-click | It is a folder with no file type of its own (slice 10q Ruling 4): File › Open…, or `vizdaw-gpui /path/Song.vizdaw` | Accepted for 27.1.0 (controller, as above) |
| A held Escape under X11 and XWayland | GPUI's X11 client reports no key repeats, so a held Escape can't be told from presses (`is_held` stays false): it closes one thing after another, as separate presses would. The block drag's rules make the extra presses harmless to a drag (slice 10r Ruling 7); on the Mac a held Escape acts once | Accepted for 27.1.0 (slice 10r); the by-hand check is L54 |

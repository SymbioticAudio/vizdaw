#![allow(dead_code)]

use crate::channel::Channel;
use crate::instrument_region::InstrumentRegion;
use crate::synthesizer_settings::SynthesizerSettings;
use crate::voice::Voice;

#[derive(Debug)]
#[non_exhaustive]
pub(crate) struct VoiceCollection {
    voices: Vec<Voice>,
    pub(crate) active_voice_count: usize,
    // VizDAW patch: counts note-ons, so the zones of one note-on can tell
    // each other from an earlier note's voices.
    note: u64,
}

impl VoiceCollection {
    pub(crate) fn new(settings: &SynthesizerSettings) -> Self {
        let mut voices: Vec<Voice> = Vec::new();
        for _i in 0..settings.maximum_polyphony {
            voices.push(Voice::new(settings));
        }

        Self {
            voices,
            active_voice_count: 0,
            note: 0,
        }
    }

    // VizDAW patch: a new note-on; its zones' voices share its number.
    pub(crate) fn begin_note(&mut self) {
        self.note = self.note.wrapping_add(1);
    }

    pub(crate) fn request_new(
        &mut self,
        region: &InstrumentRegion,
        channel: i32,
    ) -> Option<&mut Voice> {
        let note = self.note;
        let voice = self.request_voice(region, channel);
        if let Some(v) = voice {
            v.note = note;
            return Some(v);
        }
        None
    }

    fn request_voice(&mut self, region: &InstrumentRegion, channel: i32) -> Option<&mut Voice> {
        // If an exclusive class is assigned to the region, an earlier note's
        // voices in that class on this channel end: the first is reused, the
        // rest are killed.
        // VizDAW patch: only an earlier note's. The original reused any voice
        // of the class, so the second zone of one note-on (the right half of
        // a stereo hi-hat) took the voice the first zone had just started.
        let exclusive_class = region.get_exclusive_class();
        if exclusive_class != 0 {
            let mut reuse = None;
            for i in 0..self.active_voice_count {
                let voice = &mut self.voices[i];
                if voice.exclusive_class() == exclusive_class
                    && voice.channel() == channel
                    && voice.note != self.note
                {
                    if reuse.is_none() {
                        reuse = Some(i);
                    } else {
                        voice.kill();
                    }
                }
            }
            if let Some(i) = reuse {
                return Some(&mut self.voices[i]);
            }
        }

        // If the number of active voices is less than the limit, use a free one.
        if (self.active_voice_count) < self.voices.len() {
            let i = self.active_voice_count;
            self.active_voice_count += 1;
            return Some(&mut self.voices[i]);
        }

        // Too many active voices...
        // Find one which has the lowest priority.
        let mut candidate: usize = 0;
        let mut lowest_priority = f32::MAX;
        for i in 0..self.active_voice_count {
            let voice = &self.voices[i];
            let priority = voice.priority();
            if priority < lowest_priority {
                lowest_priority = priority;
                candidate = i;
            } else if priority == lowest_priority {
                // Same priority...
                // The older one should be more suitable for reuse.
                if voice.voice_length() > self.voices[candidate].voice_length() {
                    candidate = i;
                }
            }
        }
        Some(&mut self.voices[candidate])
    }

    pub(crate) fn process(&mut self, data: &[i16], channels: &[Channel]) {
        let mut i: usize = 0;

        loop {
            if i == self.active_voice_count {
                return;
            }

            if self.voices[i].process(data, channels) {
                i += 1;
            } else {
                self.active_voice_count -= 1;
                self.voices.swap(i, self.active_voice_count);
            }
        }
    }

    pub(crate) fn get_active_voices(&mut self) -> &mut [Voice] {
        &mut self.voices[0..self.active_voice_count]
    }

    pub(crate) fn clear(&mut self) {
        self.active_voice_count = 0;
    }
}

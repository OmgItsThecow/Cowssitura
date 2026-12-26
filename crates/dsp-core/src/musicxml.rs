//! Zero-dependency MusicXML (`.musicxml` / `.xml`) monophonic melody parser.
//!
//! Extracts tempo, time signature, vocal/melody part preference, tied notes,
//! and durations into Cowssitura's `MelodyPhrase` for 2–4 bar Phrase Looper practice.

use crate::midi_looper::{MelodyPhrase, MidiMelodyNote};

/// Parse an uncompressed MusicXML (`.musicxml` / `.xml`) document into a `MelodyPhrase`.
pub fn parse_musicxml_bytes(bytes: &[u8], fallback_title: String) -> Result<MelodyPhrase, String> {
    if bytes.starts_with(b"PK") {
        return Err(
            "Compressed .mxl MusicXML files are not supported yet; export as uncompressed .musicxml or .xml."
                .into(),
        );
    }

    let raw = std::str::from_utf8(bytes).map_err(|_| "MusicXML file is not valid UTF-8.".to_string())?;
    let xml = raw.trim_start_matches('\u{feff}');

    if !xml.contains("<score-partwise") && !xml.contains("<measure") {
        return Err("Invalid MusicXML file: missing <score-partwise> or <measure>.".into());
    }

    let title = extract_tag_text(xml, "movement-title")
        .or_else(|| extract_tag_text(xml, "work-title"))
        .map(|s| decode_xml_entities(s.trim()))
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_title);

    let preferred_part_id = find_preferred_vocal_part_id(xml);

    let mut best_notes: Vec<MidiMelodyNote> = Vec::new();
    let mut best_bpm = 92.0_f32;
    let mut best_bpb = 4_u32;

    let mut search_pos = 0usize;
    while let Some(part_start_rel) = xml[search_pos..].find("<part ") {
        let part_start = search_pos + part_start_rel;
        let Some(tag_end_rel) = xml[part_start..].find('>') else {
            break;
        };
        let tag_header = &xml[part_start..part_start + tag_end_rel + 1];
        let part_id = extract_attr(tag_header, "id").unwrap_or_default();

        let body_start = part_start + tag_end_rel + 1;
        let Some(part_end_rel) = xml[body_start..].find("</part>") else {
            break;
        };
        let part_body = &xml[body_start..body_start + part_end_rel];
        search_pos = body_start + part_end_rel + 7;

        let (notes, bpm, bpb) = parse_part_measures(part_body);
        if notes.is_empty() {
            continue;
        }

        let is_pref = preferred_part_id.as_deref() == Some(part_id.as_str());
        if is_pref {
            best_notes = notes;
            best_bpm = bpm;
            best_bpb = bpb;
            break;
        } else if notes.len() > best_notes.len() {
            best_notes = notes;
            best_bpm = bpm;
            best_bpb = bpb;
        }
    }

    if best_notes.is_empty() {
        return Err("No pitched melody notes found in MusicXML file.".into());
    }

    best_notes.sort_by(|a, b| a.start_beat.total_cmp(&b.start_beat));
    let max_beat = best_notes
        .iter()
        .map(|n| n.start_beat + n.duration_beats)
        .fold(best_bpb as f32, f32::max);
    let total_bars = ((max_beat / best_bpb as f32).ceil() as u32).clamp(1, 64);
    let root_midi = best_notes[0].midi_note.clamp(40, 76);

    Ok(MelodyPhrase {
        id: format!("custom-xml-{:08x}", crate::fnv1a_32(bytes)),
        title,
        default_bpm: best_bpm,
        beats_per_bar: best_bpb,
        total_bars,
        root_midi,
        notes: best_notes,
    })
}

fn find_preferred_vocal_part_id(xml: &str) -> Option<String> {
    let mut pos = 0usize;
    while let Some(rel) = xml[pos..].find("<score-part ") {
        let start = pos + rel;
        let tag_end = xml[start..].find('>')? + start;
        let id = extract_attr(&xml[start..=tag_end], "id")?;
        let close_rel = xml[tag_end..].find("</score-part>")?;
        let block = &xml[tag_end..tag_end + close_rel];
        pos = tag_end + close_rel + 13;

        if let Some(name) = extract_tag_text(block, "part-name") {
            let lower = name.to_lowercase();
            if [
                "voice", "vocal", "soprano", "alto", "tenor", "baritone", "bass", "melody",
                "lead", "cantus", "voz",
            ]
            .iter()
            .any(|k| lower.contains(k))
            {
                return Some(id);
            }
        }
    }
    None
}

fn parse_part_measures(part_body: &str) -> (Vec<MidiMelodyNote>, f32, u32) {
    let mut notes: Vec<MidiMelodyNote> = Vec::new();
    let mut divisions = 1.0_f32;
    let mut bpm = 92.0_f32;
    let mut beats_per_bar = 4_u32;
    let mut cursor_beats = 0.0_f32;
    let mut primary_voice: Option<String> = None;

    let mut pos = 0usize;
    while let Some(m_start_rel) = part_body[pos..].find("<measure") {
        let m_start = pos + m_start_rel;
        let Some(tag_end_rel) = part_body[m_start..].find('>') else {
            break;
        };
        let body_start = m_start + tag_end_rel + 1;
        let Some(m_end_rel) = part_body[body_start..].find("</measure>") else {
            break;
        };
        let measure = &part_body[body_start..body_start + m_end_rel];
        pos = body_start + m_end_rel + 10;

        if let Some(div_txt) = extract_tag_text(measure, "divisions") {
            if let Ok(d) = div_txt.trim().parse::<f32>() {
                if d.is_finite() && d > 0.0 {
                    divisions = d;
                }
            }
        }
        if let Some(time_block) = extract_tag_text(measure, "time") {
            let b_type = extract_tag_text(time_block, "beat-type")
                .and_then(|s| s.trim().parse::<u32>().ok())
                .unwrap_or(4);
            if b_type > 0 && b_type <= 32 {
                if let Some(beats_val) = extract_tag_text(time_block, "beats")
                    .and_then(|s| s.trim().parse::<u32>().ok())
                {
                    let q_per_bar = (beats_val as f32 * 4.0 / b_type as f32).round() as u32;
                    beats_per_bar = q_per_bar.clamp(2, 12);
                }
            }
        }
        if let Some(snd_rel) = measure.find("<sound ") {
            if let Some(end_rel) = measure[snd_rel..].find('>') {
                if let Some(t_str) = extract_attr(&measure[snd_rel..snd_rel + end_rel + 1], "tempo") {
                    if let Ok(t) = t_str.parse::<f32>() {
                        if t.is_finite() {
                            bpm = t.clamp(45.0, 180.0);
                        }
                    }
                }
            }
        }
        if let Some(pm_txt) = extract_tag_text(measure, "per-minute") {
            if let Ok(t) = pm_txt.trim().parse::<f32>() {
                if t.is_finite() {
                    bpm = t.clamp(45.0, 180.0);
                }
            }
        }

        // Walk <note>, <backup>, and <forward> in measure order
        let mut measure_max_beat = cursor_beats;
        let mut cur = 0usize;
        while cur < measure.len() {
            let next_note = measure[cur..].find("<note");
            let next_back = measure[cur..].find("<backup>");
            let next_fwd = measure[cur..].find("<forward>");

            let earliest = [
                next_note.map(|i| (i, 0)),
                next_back.map(|i| (i, 1)),
                next_fwd.map(|i| (i, 2)),
            ]
            .into_iter()
            .flatten()
            .min_by_key(|&(i, _)| i);

            let Some((rel, kind)) = earliest else {
                break;
            };
            let elem_start = cur + rel;

            match kind {
                1 => {
                    let Some(end_rel) = measure[elem_start..].find("</backup>") else {
                        break;
                    };
                    let block = &measure[elem_start..elem_start + end_rel];
                    if let Some(d) = extract_tag_text(block, "duration")
                        .and_then(|s| s.trim().parse::<f32>().ok())
                        .filter(|d| d.is_finite() && *d >= 0.0)
                    {
                        cursor_beats = (cursor_beats - d / divisions).max(0.0);
                    }
                    cur = elem_start + end_rel + 9;
                }
                2 => {
                    let Some(end_rel) = measure[elem_start..].find("</forward>") else {
                        break;
                    };
                    let block = &measure[elem_start..elem_start + end_rel];
                    if let Some(d) = extract_tag_text(block, "duration")
                        .and_then(|s| s.trim().parse::<f32>().ok())
                        .filter(|d| d.is_finite() && *d >= 0.0)
                    {
                        cursor_beats += d / divisions;
                        measure_max_beat = measure_max_beat.max(cursor_beats);
                    }
                    cur = elem_start + end_rel + 10;
                }
                _ => {
                    let Some(end_rel) = measure[elem_start..].find("</note>") else {
                        break;
                    };
                    let note_xml = &measure[elem_start..elem_start + end_rel];
                    cur = elem_start + end_rel + 7;

                    if note_xml.contains("<grace") {
                        continue;
                    }
                    if let Some(staff_txt) = extract_tag_text(note_xml, "staff") {
                        if staff_txt.trim() != "1" {
                            continue;
                        }
                    }
                    if let Some(voice_txt) = extract_tag_text(note_xml, "voice") {
                        let v = voice_txt.trim().to_string();
                        match &primary_voice {
                            None => primary_voice = Some(v),
                            Some(pv) if pv != &v => continue,
                            _ => {}
                        }
                    }

                    let dur_beats = extract_tag_text(note_xml, "duration")
                        .and_then(|s| s.trim().parse::<f32>().ok())
                        .filter(|d| d.is_finite() && *d > 0.0)
                        .map(|d| (d / divisions).max(0.05))
                        .unwrap_or(1.0);

                    if note_xml.contains("<chord") {
                        continue;
                    }
                    if note_xml.contains("<rest") {
                        cursor_beats += dur_beats;
                        measure_max_beat = measure_max_beat.max(cursor_beats);
                        continue;
                    }

                    if let Some(pitch_xml) = extract_tag_text(note_xml, "pitch") {
                        if let Some(midi_note) = parse_pitch_midi(pitch_xml) {
                            let is_tie_stop = note_xml.contains("<tie type=\"stop\"")
                                || note_xml.contains("<tie type='stop'");
                            let mut merged = false;
                            if is_tie_stop {
                                if let Some(prev) = notes.last_mut() {
                                    let prev_end = prev.start_beat + prev.duration_beats;
                                    if prev.midi_note == midi_note
                                        && (prev_end - cursor_beats).abs() <= 0.08
                                    {
                                        prev.duration_beats += dur_beats;
                                        merged = true;
                                    }
                                }
                            }
                            if !merged {
                                notes.push(MidiMelodyNote {
                                    start_beat: cursor_beats,
                                    duration_beats: dur_beats,
                                    midi_note,
                                });
                            }
                        }
                    }

                    cursor_beats += dur_beats;
                    measure_max_beat = measure_max_beat.max(cursor_beats);
                }
            }
        }
        cursor_beats = measure_max_beat;
    }

    (notes, bpm, beats_per_bar)
}

fn parse_pitch_midi(pitch_xml: &str) -> Option<i32> {
    let step = extract_tag_text(pitch_xml, "step")?.trim();
    let step_semi = match step {
        "C" => 0,
        "D" => 2,
        "E" => 4,
        "F" => 5,
        "G" => 7,
        "A" => 9,
        "B" => 11,
        _ => return None,
    };
    let alter = extract_tag_text(pitch_xml, "alter")
        .and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|a| a.is_finite())
        .map(|a| a.round() as i32)
        .unwrap_or(0);
    let octave = extract_tag_text(pitch_xml, "octave")?
        .trim()
        .parse::<i32>()
        .ok()?;
    Some(((octave + 1) * 12 + step_semi + alter).clamp(0, 127))
}

fn extract_tag_text<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open_plain = format!("<{tag}>");
    let open_space = format!("<{tag} ");
    let open_nl = format!("<{tag}\n");
    let open_tab = format!("<{tag}\t");

    let earliest = [
        xml.find(&open_plain).map(|i| (i, true)),
        xml.find(&open_space).map(|i| (i, false)),
        xml.find(&open_nl).map(|i| (i, false)),
        xml.find(&open_tab).map(|i| (i, false)),
    ]
    .into_iter()
    .flatten()
    .min_by_key(|&(i, _)| i)?;

    let start = if earliest.1 {
        earliest.0 + open_plain.len()
    } else {
        xml[earliest.0..].find('>')? + earliest.0 + 1
    };
    let close = format!("</{tag}>");
    let end = xml[start..].find(&close)? + start;
    Some(&xml[start..end])
}

fn extract_attr(tag_header: &str, attr: &str) -> Option<String> {
    for quote in ['"', '\''] {
        let pat = format!("{attr}={quote}");
        let mut offset = 0usize;
        while let Some(rel) = tag_header[offset..].find(&pat) {
            let idx = offset + rel;
            let boundary_ok = idx == 0
                || tag_header.as_bytes()[idx - 1].is_ascii_whitespace();
            if boundary_ok {
                let val_start = idx + pat.len();
                if let Some(val_end) = tag_header[val_start..].find(quote) {
                    return Some(tag_header[val_start..val_start + val_end].to_string());
                }
            }
            offset = idx + 1;
        }
    }
    None
}

fn decode_xml_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

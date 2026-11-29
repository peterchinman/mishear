//! Bindings for the web app (`web/`): an engine built from fetched bytes,
//! every knob as a field of one request, and the catalog of presets and
//! defaults so the page never restates them.

use serde::{Deserialize, Serialize};
use tsify::Tsify;
use wasm_bindgen::prelude::*;

use crate::bigrams::BigramTable;
use crate::cost::{CostConfig, CostModel};
use crate::deform::VowelChart;
use crate::engine::{Engine, MishearConfig, Variety};
use crate::lexicon::{
    BIGRAM_PRIOR, Frequency, Lexicon, SpellingVariants, WordId, parse_frequencies,
};
use crate::phone::Ph;
use crate::search::{PronunciationExclusion, SearchConfig, StartingSound, word_cost};
use crate::spec::{self, StepSpec};
use crate::{accents, knobs};
use std::{ops::Range, sync::Arc};

/// What the lexicon is built from; changing any of these rebuilds it.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
pub struct LexiconOptions {
    /// The most frequent words kept.
    pub vocabulary: usize,
    /// Every CMUdict pronunciation, or only the first.
    pub all_pronunciations: bool,
    /// Bigram smoothing μ.
    pub bigram_prior: f32,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum StepDto {
    Accent(String),
    Knob(String),
    Vowels(String),
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
pub struct DeformationDto {
    pub steps: Vec<StepDto>,
    pub intensity: f32,
    pub seed: u32,
}

/// [`CostConfig`], flattened.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
pub struct CostDto {
    pub vowel_substitution: f32,
    pub consonant_substitution: f32,
    pub stressed_vowel_indel: f32,
    pub unstressed_vowel_indel: f32,
    pub consonant_indel: f32,
    pub stress_mismatch: f32,
    /// `null`: no swaps.
    pub swap: Option<f32>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Tsify)]
#[serde(untagged)]
pub enum StartingSoundDto {
    Sound(String),
    ShuffleSeed(u32),
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
pub struct SearchDto {
    pub results: usize,
    /// Every match within this cost; `null` for the exact top `results`.
    pub within: Option<f32>,
    /// Cost per nat of a word's rarity beyond the familiar words'.
    pub commonness: f32,
    /// The listener's vocabulary: the lexicon's most frequent words that pay
    /// no commonness; `null`: every word pays for all its rarity.
    pub familiar: Option<usize>,
    /// Cost per nat of a word's misfit after the one before; 0 scores words
    /// alone (and needs no word-pair counts).
    pub fit: f32,
    pub word_penalty: f32,
    /// An ARPAbet symbol to visit first, or a seed for shuffling starting sounds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starting_sound: Option<StartingSoundDto>,
    pub shortlist: usize,
    /// With bigrams, partial matches kept per position.
    pub beam: usize,
    pub distinct_sounds: bool,
    pub novelty: f32,
    pub function_share: f32,
    /// Cost per heard word sharing a stem with a word of the line.
    pub root: f32,
    /// Reward per word boundary of the line a hearing cuts across (charged
    /// on each one it keeps).
    pub crossing: f32,
    /// Cost per word an earlier hearing used (or a homophone), so each
    /// hearing differs from those above it; 0: the plain top `results`.
    pub variety: f32,
    /// How far the top-N search may raise its bound.
    pub max_bound: f32,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Deform the text, then hear it back.
    Mishear,
    /// Hear ARPAbet phonemes (no deformation, no novelty).
    Phonemes,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
pub struct RequestDto {
    pub mode: Mode,
    pub text: String,
    pub deformation: DeformationDto,
    pub search: SearchDto,
    pub cost: CostDto,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub excluded_pronunciations: Option<Vec<PronunciationExclusionDto>>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Tsify)]
pub struct PronunciationExclusionDto {
    pub start: usize,
    pub end: usize,
    pub pronunciation: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub word: Option<String>,
}

impl From<SearchDto> for MishearConfig {
    fn from(s: SearchDto) -> Self {
        let starting_sound = match s.starting_sound {
            Some(StartingSoundDto::Sound(symbol)) => Ph::consonant(&symbol)
                .or_else(|| Ph::vowel(&symbol, 0))
                .map_or(StartingSound::Default, StartingSound::First),
            Some(StartingSoundDto::ShuffleSeed(seed)) => StartingSound::Shuffle(seed),
            None => StartingSound::Default,
        };
        Self {
            search: SearchConfig {
                results: s.results.max(1),
                bound: s.within.unwrap_or(2.0),
                commonness: s.commonness,
                familiar: s.familiar,
                fit: s.fit,
                word_penalty: s.word_penalty,
                starting_sound,
                shortlist: s.shortlist,
                beam: s.beam.max(1),
                distinct_sounds: s.distinct_sounds,
                ..SearchConfig::default()
            },
            novelty: s.novelty,
            function_word_share: s.function_share,
            root: s.root,
            crossing: s.crossing,
            variety: s.variety,
            max_bound: s.within.unwrap_or(s.max_bound),
        }
    }
}

#[derive(Serialize, Debug, Tsify)]
pub struct WordDto {
    pub text: String,
    pub phonemes: Vec<String>,
    pub deformed: Vec<String>,
}

#[derive(Serialize, Debug, Tsify)]
pub struct SenseScoreDto {
    /// Unweighted word-pair misfit, in nats.
    pub misfit: f32,
    /// The misfit times the Sense weight, before flooring the word cost.
    pub weighted: f32,
    /// Actual change to the word's cost after flooring.
    pub applied: f32,
}

#[derive(Serialize, Debug, Tsify)]
pub struct HeardWordDto {
    pub text: String,
    /// The input phonemes it covers: `[start, end)`.
    pub start: usize,
    pub end: usize,
    /// Identifies the selected pronunciation within the current lexicon.
    pub pronunciation: u32,
    /// The phonemes of the pronunciation selected by the search.
    pub phonemes: Vec<String>,
    /// The cost change from the previous word, when pair scoring applies.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sense: Option<SenseScoreDto>,
}

#[derive(Serialize, Debug, Tsify)]
pub struct HearingDto {
    pub text: String,
    pub cost: f32,
    pub phonetic: f32,
    pub shared: usize,
    /// Its other words sharing a stem with one of the line's.
    pub related: usize,
    /// The line's word boundaries it keeps.
    pub kept: usize,
    /// Its words an earlier hearing used (or a homophone).
    pub reused: usize,
    pub words: Vec<HeardWordDto>,
}

#[derive(Serialize, Debug, Tsify)]
pub struct StatsDto {
    pub bound: f32,
    pub rounds: usize,
    pub nodes: f64,
    pub edges: usize,
}

#[derive(Serialize, Debug, Tsify)]
#[tsify(into_wasm_abi)]
pub struct ResultDto {
    /// The line's words (empty in phoneme mode).
    pub words: Vec<WordDto>,
    /// What was heard: the deformed phonemes, flattened.
    pub input: Vec<String>,
    /// The line's word boundaries, as positions in `input`.
    pub boundaries: Vec<usize>,
    pub hearings: Vec<HearingDto>,
    pub stats: StatsDto,
    pub deformation: String,
}

#[derive(Serialize, Debug, Tsify)]
pub struct PreviewVowelDto {
    pub symbol: String,
    pub start: [f32; 2],
    pub end: [f32; 2],
    pub moved_start: [f32; 2],
    pub moved_end: [f32; 2],
    pub becomes: String,
}

#[derive(Serialize, Debug, Tsify)]
#[tsify(into_wasm_abi)]
pub struct PreviewDto {
    pub vowels: Vec<PreviewVowelDto>,
}

#[derive(Serialize, Debug, Tsify)]
pub struct PresetDto {
    pub name: String,
    pub description: String,
}

#[derive(Serialize, Debug, Tsify)]
#[tsify(into_wasm_abi)]
pub struct CatalogDto {
    pub accents: Vec<PresetDto>,
    pub knobs: Vec<String>,
}

#[derive(Serialize, Debug, Tsify)]
#[tsify(into_wasm_abi)]
pub struct DefaultsDto {
    pub lexicon: LexiconOptions,
    pub search: SearchDto,
    pub cost: CostDto,
}

#[derive(Serialize, Debug, Tsify)]
#[tsify(into_wasm_abi)]
pub struct LexiconInfoDto {
    pub words: usize,
    pub trie_nodes: usize,
    pub bigrams: bool,
    /// Word pairs in the loaded counts.
    pub bigram_pairs: usize,
}

impl From<CostDto> for CostConfig {
    fn from(c: CostDto) -> Self {
        Self {
            vowel_substitution: c.vowel_substitution,
            consonant_substitution: c.consonant_substitution,
            stressed_vowel_indel: c.stressed_vowel_indel,
            unstressed_vowel_indel: c.unstressed_vowel_indel,
            consonant_indel: c.consonant_indel,
            stress_mismatch: c.stress_mismatch,
            swap: c.swap,
        }
    }
}

impl From<CostConfig> for CostDto {
    fn from(c: CostConfig) -> Self {
        Self {
            vowel_substitution: c.vowel_substitution,
            consonant_substitution: c.consonant_substitution,
            stressed_vowel_indel: c.stressed_vowel_indel,
            unstressed_vowel_indel: c.unstressed_vowel_indel,
            consonant_indel: c.consonant_indel,
            stress_mismatch: c.stress_mismatch,
            swap: c.swap,
        }
    }
}

fn steps(d: &DeformationDto) -> Vec<StepSpec> {
    d.steps
        .iter()
        .map(|s| match s {
            StepDto::Accent(n) => StepSpec::Accent(n.clone()),
            StepDto::Knob(n) => StepSpec::Knob(n.clone()),
            StepDto::Vowels(n) => StepSpec::Vowels(n.clone()),
        })
        .collect()
}

fn spelled(phonemes: &[Ph]) -> Vec<String> {
    phonemes.iter().map(ToString::to_string).collect()
}

fn heard_words(
    lexicon: &Lexicon,
    config: &SearchConfig,
    words: impl IntoIterator<Item = WordId>,
    spans: &[Range<usize>],
    pronunciations: &[u32],
) -> Vec<HeardWordDto> {
    let bigrams = config.bigrams(lexicon);
    let mut previous = None;
    words
        .into_iter()
        .zip(spans)
        .zip(pronunciations)
        .map(|((word, span), &pronunciation)| {
            let sense = previous.filter(|_| bigrams).map(|prev| {
                let misfit = lexicon.misfit(Some(prev), word);
                SenseScoreDto {
                    misfit,
                    weighted: config.fit * misfit,
                    applied: word_cost(lexicon, config, Some(prev), word)
                        - word_cost(lexicon, config, None, word),
                }
            });
            previous = Some(word);
            HeardWordDto {
                text: lexicon.word(word).to_string(),
                start: span.start,
                end: span.end,
                pronunciation,
                phonemes: spelled(&lexicon.pronunciation(pronunciation)),
                sense,
            }
        })
        .collect()
}

/// The engine and what it was built from.
#[wasm_bindgen]
pub struct MishearApp {
    engine: Engine,
    frequencies: Vec<Frequency>,
    lexicon: LexiconOptions,
    cost: Option<CostDto>,
}

#[wasm_bindgen]
impl MishearApp {
    /// Builds the engine from CMUdict's bytes, the word-frequency list, and
    /// optionally the word-pair counts (or later, with `loadBigrams`).
    #[wasm_bindgen(constructor)]
    pub fn new(
        cmudict: &[u8],
        frequencies: &str,
        bigrams: Option<Vec<u8>>,
        lexicon: LexiconOptions,
    ) -> Result<MishearApp, JsError> {
        let dict = mime_reader::CmuDictionary::from_bytes(cmudict)?;
        let frequencies = parse_frequencies(frequencies).map_err(|e| JsError::new(&e))?;
        let engine = Engine::new(
            dict,
            &frequencies,
            lexicon.vocabulary,
            lexicon.all_pronunciations,
        );
        let mut app = Self {
            engine,
            frequencies,
            lexicon,
            cost: None,
        };
        if let Some(bytes) = bigrams {
            app.set_bigrams(&bytes)?;
        }
        Ok(app)
    }

    /// Reads British, Canadian and Australian spellings and their American
    /// ones (`variant<TAB>american` lines, VarCon's
    /// `varcon-to-american.tsv`), so "neighbors" counts as the line's own
    /// "neighbour's".
    #[wasm_bindgen(js_name = setSpellingVariants)]
    pub fn set_spelling_variants(&mut self, text: &str) -> Result<(), JsError> {
        let variants = SpellingVariants::parse(text).map_err(|e| JsError::new(&e))?;
        self.engine.set_spelling_variants(variants);
        Ok(())
    }

    /// Adds word-pair counts (a `BigramTable` file, packed or text),
    /// smoothed with the lexicon options' `bigram_prior`.
    #[wasm_bindgen(js_name = loadBigrams)]
    pub fn set_bigrams(&mut self, bytes: &[u8]) -> Result<(), JsError> {
        let table = BigramTable::parse(bytes).map_err(|e| JsError::new(&e))?;
        self.engine
            .lexicon
            .attach_bigrams(Arc::new(table), self.lexicon.bigram_prior);
        Ok(())
    }

    /// Rebuilds the lexicon if `lexicon` differs from the current options.
    #[wasm_bindgen(js_name = setLexicon)]
    pub fn set_lexicon(&mut self, lexicon: LexiconOptions) -> Result<(), JsError> {
        if lexicon == self.lexicon {
            return Ok(());
        }
        let rebuild = lexicon.vocabulary != self.lexicon.vocabulary
            || lexicon.all_pronunciations != self.lexicon.all_pronunciations;
        self.lexicon = lexicon;
        if rebuild {
            self.rebuild();
        }
        // The table stays; only the smoothing may have changed.
        if let Some((table, _)) = self.engine.lexicon.bigram_table() {
            self.engine
                .lexicon
                .attach_bigrams(table, lexicon.bigram_prior);
        }
        Ok(())
    }

    #[wasm_bindgen(js_name = lexiconInfo)]
    pub fn lexicon_info(&self) -> LexiconInfoDto {
        LexiconInfoDto {
            words: self.engine.lexicon.len(),
            trie_nodes: self.engine.lexicon.node_count(),
            bigrams: self.engine.lexicon.has_bigrams(),
            bigram_pairs: self
                .engine
                .lexicon
                .bigram_table()
                .map_or(0, |(table, _)| table.len()),
        }
    }

    /// Rebuilds the lexicon from the current options.
    fn rebuild(&mut self) {
        self.engine.rebuild_lexicon(
            &self.frequencies,
            self.lexicon.vocabulary,
            self.lexicon.all_pronunciations,
        );
    }

    fn update_cost(&mut self, cost: CostDto) {
        if self.cost != Some(cost) {
            self.engine.cost = CostModel::new(cost.into());
            self.cost = Some(cost);
        }
    }

    /// Runs one request: deform and hear text, or hear phonemes.
    pub fn run(&mut self, request: RequestDto) -> Result<ResultDto, JsError> {
        self.update_cost(request.cost);
        let mut config: MishearConfig = request.search.into();
        let lexicon = &self.engine.lexicon;
        config.search.excluded_pronunciations = request
            .excluded_pronunciations
            .unwrap_or_default()
            .into_iter()
            .map(|x| PronunciationExclusion {
                span: x.start..x.end,
                pronunciation: x.pronunciation,
                word: x.word.as_deref().and_then(|word| lexicon.id(word)),
            })
            .collect();
        match request.mode {
            Mode::Phonemes => {
                let input = Ph::parse_all(&request.text)
                    .filter(|p| !p.is_empty())
                    .ok_or_else(|| JsError::new("expected ARPAbet phonemes, e.g. K IH1 S"))?;
                let variety = Variety {
                    variety: config.variety,
                    root: config.root,
                    function_word_share: config.function_word_share,
                };
                let (matches, stats) = self.engine.hear_varied(
                    &input,
                    &config.search,
                    variety,
                    config.max_bound,
                    |_| false,
                );
                Ok(ResultDto {
                    words: Vec::new(),
                    input: spelled(&input),
                    boundaries: Vec::new(),
                    hearings: matches
                        .iter()
                        .map(|(m, reused)| HearingDto {
                            text: m.text(lexicon),
                            cost: m.cost,
                            phonetic: m.phonetic,
                            shared: 0,
                            related: 0,
                            kept: 0,
                            reused: *reused,
                            words: heard_words(
                                lexicon,
                                &config.search,
                                m.words.iter().copied(),
                                &m.spans,
                                &m.pronunciations,
                            ),
                        })
                        .collect(),
                    stats: StatsDto {
                        bound: stats.bound,
                        rounds: stats.rounds,
                        nodes: stats.nodes as f64,
                        edges: stats.edges,
                    },
                    deformation: String::new(),
                })
            }
            Mode::Mishear => {
                let deformation = spec::deformation(
                    &steps(&request.deformation),
                    request.deformation.intensity,
                    u64::from(request.deformation.seed),
                )
                .map_err(|e| JsError::new(&e))?;
                let m = self
                    .engine
                    .mishear(&request.text, &deformation, &config)
                    .map_err(|e| JsError::new(&e))?;
                Ok(ResultDto {
                    words: m
                        .reading
                        .words
                        .iter()
                        .zip(&m.reading.phonemes)
                        .zip(&m.deformed)
                        .map(|((w, before), after)| WordDto {
                            text: w.clone(),
                            phonemes: spelled(before),
                            deformed: spelled(after),
                        })
                        .collect(),
                    input: spelled(&m.deformed.concat()),
                    boundaries: m.boundaries.clone(),
                    hearings: m
                        .heard
                        .iter()
                        .map(|h| HearingDto {
                            text: h.text.clone(),
                            cost: h.cost,
                            phonetic: h.phonetic,
                            shared: h.shared,
                            related: h.related,
                            kept: h.kept,
                            reused: h.reused,
                            words: heard_words(
                                lexicon,
                                &config.search,
                                h.words.iter().map(|word| {
                                    lexicon.id(word).expect("heard word is in the lexicon")
                                }),
                                &h.spans,
                                &h.pronunciations,
                            ),
                        })
                        .collect(),
                    stats: StatsDto {
                        bound: m.stats.bound,
                        rounds: m.stats.rounds,
                        nodes: m.stats.nodes as f64,
                        edges: m.stats.edges,
                    },
                    deformation: deformation.name,
                })
            }
        }
    }

    /// Where the deformation's vowel moves take every vowel on the chart.
    pub fn preview(&self, deformation: DeformationDto) -> Result<PreviewDto, JsError> {
        let d = spec::deformation(&steps(&deformation), 1.0, 0).map_err(|e| JsError::new(&e))?;
        let pt = |p: crate::deform::Point| [p.0, p.1];
        Ok(PreviewDto {
            vowels: VowelChart::general_american()
                .preview(&d)
                .into_iter()
                .map(|v| PreviewVowelDto {
                    symbol: v.symbol.to_string(),
                    start: pt(v.start),
                    end: pt(v.end),
                    moved_start: pt(v.moved_start),
                    moved_end: pt(v.moved_end),
                    becomes: v.becomes.to_string(),
                })
                .collect(),
        })
    }
}

/// The accent presets and consonant knobs.
#[wasm_bindgen]
pub fn catalog() -> CatalogDto {
    CatalogDto {
        accents: accents::PRESETS
            .iter()
            .map(|&(name, description)| PresetDto {
                name: name.into(),
                description: description.into(),
            })
            .collect(),
        knobs: knobs::CONSONANT_KNOBS
            .iter()
            .map(|k| k.to_string())
            .collect(),
    }
}

/// Every knob's default.
#[wasm_bindgen]
pub fn defaults() -> DefaultsDto {
    let mishear = MishearConfig::default();
    let search = mishear.search.clone();
    DefaultsDto {
        lexicon: LexiconOptions {
            vocabulary: 50_000,
            all_pronunciations: true,
            bigram_prior: BIGRAM_PRIOR,
        },
        search: SearchDto {
            results: mishear.search.results,
            within: None,
            commonness: search.commonness,
            familiar: search.familiar,
            fit: search.fit,
            word_penalty: search.word_penalty,
            starting_sound: None,
            shortlist: search.shortlist,
            beam: search.beam,
            distinct_sounds: search.distinct_sounds,
            novelty: mishear.novelty,
            function_share: mishear.function_word_share,
            root: mishear.root,
            crossing: mishear.crossing,
            variety: mishear.variety,
            max_bound: mishear.max_bound,
        },
        cost: CostConfig::default().into(),
    }
}

//! How payloads get into their places.

use serde::{Deserialize, Serialize};

use super::payloads::{Payload, PayloadSet, Payloads};
use super::template::Template;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// One set, for one place after the other.
    Sniper,
    /// One set, the same payload in all places.
    BatteringRam,
    /// A set for every place, all turning together.
    Pitchfork,
    /// A set for every place, in every combination.
    ClusterBomb,
}

impl Kind {
    pub fn sets(self, positions: usize) -> usize {
        match self {
            Kind::Sniper | Kind::BatteringRam => 1,
            Kind::Pitchfork | Kind::ClusterBomb => positions,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shot {
    /// 0 is the request as it was, to compare with.
    pub number: u64,
    /// The place that is attacked, for a sniper.
    pub position: Option<usize>,
    pub payloads: Vec<Vec<u8>>,
    pub request: Vec<u8>,
}

/// The place that is attacked by a sniper, and the payloads.
type Filled = (Option<usize>, Vec<Vec<u8>>);

/// All requests of an attack, one after the other.
pub struct Attack {
    template: Template,
    kind: Kind,
    sets: Vec<PayloadSet>,
    running: Vec<Payloads>,
    /// The payloads that a cluster bomb is at, or empty before the first.
    current: Vec<Vec<u8>>,
    position: usize,
    number: u64,
    ended: bool,
}

impl Attack {
    pub fn new(raw: &[u8], kind: Kind, sets: &[PayloadSet]) -> Result<Attack, String> {
        let template = Template::parse(raw)?;
        if template.positions() == 0 {
            return Err("Mark at least one place for payloads with § first".into());
        }
        let needed = kind.sets(template.positions());
        if sets.len() < needed {
            return Err(format!("This kind of attack needs {needed} payload sets, one for every place"));
        }
        let sets = sets[..needed].to_vec();
        let running = sets.iter().map(PayloadSet::open).collect::<Result<_, _>>()?;
        Ok(Attack { template, kind, sets, running, current: Vec::new(), position: 0, number: 0, ended: false })
    }

    /// With the first request. `None` if it is more than can be counted.
    pub fn total(&self) -> Option<u64> {
        let counts: Vec<Option<u64>> = self.sets.iter().map(|set| set.count().ok().flatten()).collect();
        let positions = self.template.positions() as u64;
        let payloads = match self.kind {
            Kind::Sniper => counts[0]?.checked_mul(positions)?,
            Kind::BatteringRam => counts[0]?,
            // One that is endless ends with the others.
            Kind::Pitchfork => counts.into_iter().flatten().min()?,
            Kind::ClusterBomb if counts.contains(&Some(0)) => 0,
            Kind::ClusterBomb => counts.into_iter().try_fold(1u64, |all, count| all.checked_mul(count?))?,
        };
        payloads.checked_add(1)
    }

    fn next_payloads(&mut self) -> Option<Result<Filled, String>> {
        match self.kind {
            Kind::Sniper => loop {
                if let Some(payload) = self.running[0].next() {
                    return Some(payload.map(|payload| (Some(self.position), vec![payload])));
                }
                self.position += 1;
                if self.position == self.template.positions() {
                    return None;
                }
                match self.sets[0].open() {
                    Ok(again) => self.running[0] = again,
                    Err(error) => return Some(Err(error)),
                }
            },
            Kind::BatteringRam => Some(self.running[0].next()?.map(|payload| (None, vec![payload]))),
            Kind::Pitchfork => {
                let next: Vec<Payload> = self.running.iter_mut().map_while(Iterator::next).collect();
                (next.len() == self.running.len()).then(|| next.into_iter().collect::<Result<_, _>>().map(|payloads| (None, payloads)))
            }
            Kind::ClusterBomb => match self.turn()? {
                Ok(()) => Some(Ok((None, self.current.clone()))),
                Err(error) => Some(Err(error)),
            },
        }
    }

    /// Goes to the next combination, as the wheels of a counter do.
    fn turn(&mut self) -> Option<Result<(), String>> {
        if self.current.is_empty() {
            let first: Vec<Payload> = self.running.iter_mut().map_while(Iterator::next).collect();
            if first.len() < self.running.len() {
                return None;
            }
            return Some(first.into_iter().collect::<Result<_, _>>().map(|first| self.current = first));
        }
        for wheel in 0..self.running.len() {
            if let Some(next) = self.running[wheel].next() {
                return Some(next.map(|next| self.current[wheel] = next));
            }
            // Around once, and the one after it goes on.
            let again = self.sets[wheel].open().and_then(|mut again| {
                let first = again.next().ok_or("A payload set has become empty")??;
                Ok((again, first))
            });
            match again {
                Ok((again, first)) => {
                    self.running[wheel] = again;
                    self.current[wheel] = first;
                }
                Err(error) => return Some(Err(error)),
            }
        }
        None
    }
}

impl Iterator for Attack {
    type Item = Result<Shot, String>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.ended {
            return None;
        }
        let number = self.number;
        self.number += 1;
        let places = self.template.positions();
        if number == 0 {
            return Some(Ok(Shot { number, position: None, payloads: Vec::new(), request: self.template.fill(&vec![None; places]) }));
        }
        let next = self.next_payloads();
        self.ended = !matches!(next, Some(Ok(_)));
        let (position, payloads) = match next? {
            Ok(next) => next,
            Err(error) => return Some(Err(error)),
        };
        let filled: Vec<Option<&[u8]>> = (0..places)
            .map(|place| match self.kind {
                Kind::Sniper => (position == Some(place)).then(|| payloads[0].as_slice()),
                Kind::BatteringRam => Some(payloads[0].as_slice()),
                Kind::Pitchfork | Kind::ClusterBomb => Some(payloads[place].as_slice()),
            })
            .collect();
        let request = self.template.fill(&filled);
        Some(Ok(Shot { number, position, payloads, request }))
    }
}

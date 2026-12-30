//! Request ancestry only for the desktop selection, on existing watches.
use super::*;
use crate::ui::tree::{Data, Input, Panel, Source};

impl View {
    pub(in crate::ui) fn tree_id(&self, index: usize) -> Option<Source> {
        if index == 0 {
            Some(Source::Local)
        } else {
            self.peers.get(index - 1).map(|p| Source::Peer(p.viewer_id))
        }
    }

    pub(in crate::ui) fn sync_trees(&mut self, open: bool, aggregate: bool, panel: Option<&Panel>) {
        let enabled = open && self.active && self.visible;
        if !enabled && !self.trees_enabled {
            return;
        }
        self.trees_enabled = enabled;
        let mut changed = false;
        for peer in &self.peers {
            let read = enabled
                && !peer.held
                && (!aggregate || !peer.watch.nested)
                && panel.is_none_or(|p| p.wants(&Source::Peer(peer.viewer_id)));
            changed |= peer.watch.request_tree(read);
        }
        if changed && self.active && self.persist {
            self.monitor.wake();
        }
    }

    pub(in crate::ui) fn tree_inputs(&self, inputs: &mut Vec<Input<'_>>) {
        let now = Instant::now();
        for peer in &self.peers {
            let (mut status, mut color) = peer.state(now, self.paused);
            let reading = peer.data(now, self.paused);
            let sample = if self.active && reading.is_some() {
                match peer.watch.tree() {
                    Some(Ok(data)) => Some(data),
                    Some(Err(())) => {
                        (status, color) = ("Tree unavailable", Tone::Warning);
                        None
                    }
                    None => None,
                }
            } else {
                None
            };
            inputs.push(Input {
                id: Source::Peer(peer.viewer_id),
                host: Some(crate::archive::cli::jobs::tree_host(
                    &peer.watch.host.history_key(),
                )),
                title: peer.watch.host.name().to_owned(),
                capacity: reading.and_then(|r| r.capacity),
                eligible: !peer.watch.nested && !peer.held,
                contributes: !peer.watch.nested && !peer.held && reading.is_some(),
                state: (status.to_owned(), color),
                memory: reading.and_then(|r| r.memory).map(|v| v[1]),
                data: Data::Remote(sample),
            });
        }
    }
}

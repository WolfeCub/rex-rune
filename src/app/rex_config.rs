//! Reload config and Copy config file path, for the server of the session on screen and,
//! while this computer's Rex config is layered over that session's host, for this
//! computer's server too (#379). Every row and notice names whose config it acts on.
//!
//! Reload sends the one `server.config_reload` Reload config has always sent, on that
//! server's own connection, once: a server reloads its `init.lua` and restarts nothing.
//! Copy copies only the path a server reported with its current keymap; the file itself is
//! never read or opened. Nothing here starts, stops, probes or connects to a server.
use super::workspace::Workspace;
use rex_rune::connection::{ConfigReload, HostCommand};
use rune::Tx;

impl Workspace {
    /// Whose Rex config host `index`'s server reads, as a possessive: "this computer's" for
    /// the saved host on this user's own socket, the host's name otherwise.
    pub(super) fn config_owner(&self, index: usize) -> String {
        if self.home_index() == Some(index) {
            return "this computer's".into();
        }
        let label = self.settings.hosts[index].label.trim();
        format!("{}'s", if label.is_empty() { "host" } else { label })
    }

    /// This computer's saved server, while its config is to be layered over the host on
    /// screen: the switch is on and the host on screen is another one. Its Reload and Copy
    /// rows are offered then, whether or not its server is running.
    pub(super) fn home_config_index(&self) -> Option<usize> {
        let home = self.home_index()?;
        (self.settings.local_rex_config && home != self.active && home < self.hosts.len())
            .then_some(home)
    }

    /// The config file path host `index`'s server reported with its current keymap.
    pub(super) fn reported_config_path(&self, index: usize) -> Option<&str> {
        let model = &self.hosts.get(index)?.model;
        let keymap = model.keymap.as_deref()?;
        (model.connected && keymap.generation == self.keymap_generation)
            .then_some(keymap.reply.config.path.as_str())
    }

    /// Ask host `index`'s server to reload its Rex config: one request on the connection
    /// on screen now, never retried; the outcome comes back as a notice naming the server.
    pub(super) fn reload_rex_config(&mut self, index: usize) {
        let owner = self.config_owner(index);
        let model = &self.hosts[index].model;
        if !model.connected {
            self.notify(format!(
                "Did not reload {owner} Rex config: its server is not connected."
            ));
            return;
        }
        let epoch = model.connection_epoch;
        self.send(index, HostCommand::ReloadConfig { epoch });
    }

    /// Copy the config file path host `index`'s server reported, and say whose it is.
    pub(super) fn copy_rex_config_path(&mut self, index: usize, tx: &mut Tx) {
        let owner = self.config_owner(index);
        match self.reported_config_path(index) {
            Some(path) => {
                tx.copy(path.to_owned());
                self.inform(format!("Copied {owner} config file path."));
            }
            None => self.notify(format!(
                "Not copied: the path of {owner} Rex config is known once its keymap arrives."
            )),
        }
    }

    /// Host `index`'s worker says how a Reload config ended.
    pub(super) fn config_reload_ended(&mut self, index: usize, outcome: ConfigReload) {
        let owner = self.config_owner(index);
        match outcome {
            ConfigReload::Reloaded => self.inform(format!("Reloaded {owner} Rex config.")),
            ConfigReload::Refused(why) => {
                self.notify(format!("Could not reload {owner} Rex config: {why}"))
            }
            ConfigReload::NotSent => self.notify(format!(
                "Did not reload {owner} Rex config: its connection changed first. Nothing was retried."
            )),
            ConfigReload::Lost => self.notify(format!(
                "Could not confirm the reload of {owner} Rex config: the connection dropped before Rex answered. Nothing was retried."
            )),
        }
    }
}

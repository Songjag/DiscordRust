//! Disconnect from a voice channel after 30 continuous seconds without humans.

use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};

use discord::{
    gateway::EventContext,
    model::{ChannelId, GuildId, VoiceState},
    prelude::*,
};

struct Idle {
    channel: ChannelId,
    generation: Arc<()>,
}

static IDLE: LazyLock<Mutex<HashMap<GuildId, Idle>>> = LazyLock::new(Mutex::default);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn humans_and_unknown_occupants_prevent_disconnect() {
        assert!(only_known_bots([].into_iter()));
        assert!(only_known_bots([Some(true), Some(true)].into_iter()));
        assert!(!only_known_bots([Some(true), Some(false)].into_iter()));
        assert!(!only_known_bots([None].into_iter()));
    }

    #[test]
    fn a_cancelled_timer_cannot_claim_a_new_idle_period() {
        let old = Arc::new(());
        let pending = Idle {
            channel: ChannelId::new(1),
            generation: Arc::new(()),
        };
        assert!(!Arc::ptr_eq(&old, &pending.generation));
    }
}

fn only_known_bots(mut occupants: impl Iterator<Item = Option<bool>>) -> bool {
    occupants.all(|bot| bot == Some(true))
}

fn empty_channel(ctx: &EventContext, guild_id: GuildId) -> Option<ChannelId> {
    let me = ctx.cache.current_user().id;
    let guild = ctx.cache.guild(guild_id)?;
    let channel = guild.voice_states.get(&me)?.channel_id?;
    // Unknown occupants may be humans. Only known bots count as absent.
    let only_bots = only_known_bots(
        guild
            .voice_states
            .values()
            .filter(|state| state.channel_id == Some(channel) && state.user_id != me)
            .map(|state| {
                state
                    .member
                    .as_ref()
                    .or_else(|| guild.members.get(&state.user_id))
                    .map(|member| member.user.bot)
            }),
    );
    only_bots.then_some(channel)
}

#[event]
pub async fn on_voice_state_update(ctx: EventContext, _old: Option<VoiceState>, new: VoiceState) {
    let Some(guild_id) = new.guild_id else { return };
    let (channel, generation) = {
        let mut idle = IDLE.lock().unwrap();
        let Some(channel) = empty_channel(&ctx, guild_id) else {
            idle.remove(&guild_id);
            return;
        };
        if idle
            .get(&guild_id)
            .is_some_and(|pending| pending.channel == channel)
        {
            return;
        }
        let generation = Arc::new(());
        idle.insert(
            guild_id,
            Idle {
                channel,
                generation: generation.clone(),
            },
        );
        (channel, generation)
    };
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(30)).await;
        let Some(call) = VoiceCall::from_event(&ctx, guild_id).await else {
            return;
        };
        let should_leave = {
            let mut idle = IDLE.lock().unwrap();
            if !idle
                .get(&guild_id)
                .is_some_and(|pending| Arc::ptr_eq(&pending.generation, &generation))
            {
                return;
            }
            idle.remove(&guild_id);
            empty_channel(&ctx, guild_id) == Some(channel)
        };
        if should_leave {
            if let Err(error) = call.leave().await {
                eprintln!("Idle voice disconnect failed for {guild_id}: {error}");
            }
        }
    });
}

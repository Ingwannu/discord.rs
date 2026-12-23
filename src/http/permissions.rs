//! Server-side permission calculations. When only a role is requested,
//! Discord includes @everyone but not a particular member's other roles.
use super::{bool_query, RestClient, RouteId, NO_BODY};
use crate::error::DiscordError;
use crate::model::{ChannelId, GuildId, PermissionsResponse, RoleId, UserId};

impl RestClient {
    /// Returns the member's guild permissions with all roles combined.
    pub async fn get_guild_member_permissions(
        &self,
        guild_id: GuildId,
        user_id: UserId,
    ) -> Result<PermissionsResponse, DiscordError> {
        self.send(
            RouteId::GetGuildMemberPermissions,
            &format!("/guilds/{guild_id}/permissions/member/{user_id}"),
            NO_BODY,
        )
        .await
    }

    /// Returns the combined guild permissions of this role and @everyone.
    pub async fn get_guild_role_permissions(
        &self,
        guild_id: GuildId,
        role_id: RoleId,
    ) -> Result<PermissionsResponse, DiscordError> {
        self.send(
            RouteId::GetGuildRolePermissions,
            &format!("/guilds/{guild_id}/permissions/role/{role_id}"),
            NO_BODY,
        )
        .await
    }

    /// Includes channel overwrites (the parent's on threads). Omit
    /// `implicit` for Discord's default masking of permissions when the
    /// member lacks View Channel or Connect. It does not mask bot targets.
    pub async fn get_channel_member_permissions(
        &self,
        channel_id: ChannelId,
        user_id: UserId,
        implicit: Option<bool>,
    ) -> Result<PermissionsResponse, DiscordError> {
        let query = bool_query("implicit", implicit);
        self.send(
            RouteId::GetChannelMemberPermissions,
            &format!("/channels/{channel_id}/permissions/member/{user_id}{query}"),
            NO_BODY,
        )
        .await
    }

    /// Includes the channel overwrites for this role and @everyone. Use
    /// `Some(false)` to request the bitfield before implicit masking.
    pub async fn get_channel_role_permissions(
        &self,
        channel_id: ChannelId,
        role_id: RoleId,
        implicit: Option<bool>,
    ) -> Result<PermissionsResponse, DiscordError> {
        let query = bool_query("implicit", implicit);
        self.send(
            RouteId::GetChannelRolePermissions,
            &format!("/channels/{channel_id}/permissions/role/{role_id}{query}"),
            NO_BODY,
        )
        .await
    }
}

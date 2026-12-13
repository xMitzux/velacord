declare namespace Phoenix {
  interface User {
    id: string;
    username: string;
    discriminator: string;
    global_name?: string | null;
    avatar: string | null;
    avatar_decoration_data?: AvatarDecorationData | null;
    collectibles?: Collectibles | null;
    display_name_styles?: DisplayNameStyle | null;
    primary_guild?: PrimaryGuild | null;
    bot?: boolean;
    system?: boolean;
    banner?: string | null;
    accent_color?: number | null;
    public_flags?: number;
  }

  interface CurrentUser extends User {
    email?: string | null;
    verified?: boolean;
    mfa_enabled?: boolean;
    premium_type?: number;
    flags?: number;
    locale?: string;
    nsfw_allowed?: boolean | null;
    age_verification_status?: number;
  }

  interface AvatarDecorationData {
    asset: string;
    sku_id: string;
    expires_at: number | null;
  }

  interface Collectibles {
    nameplate: NameplateData | null;
  }

  interface NameplateData {
    asset: string;
    sku_id: string;
    label: string;
    palette: string;
    expires_at: number | null;
  }

  interface DisplayNameStyle {
    font_id: number;
    effect_id: number;
    colors: number[];
  }

  interface PrimaryGuild {
    identity_enabled: boolean | null;
    identity_guild_id: string | null;
    tag: string | null;
    badge: string | null;
  }

  interface GuildMember {
    user: User;
    nick?: string | null;
    avatar?: string | null;
    avatar_decoration_data?: AvatarDecorationData | null;
    collectibles?: Collectibles | null;
    display_name_styles?: DisplayNameStyle | null;
    banner?: string | null;
    bio?: string | null;
    roles: string[];
    joined_at: string;
    premium_since?: string | null;
    deaf?: boolean;
    mute?: boolean;
    pending?: boolean;
    communication_disabled_until?: string | null;
    unusual_dm_activity_until?: string | null;
    flags: number;
    permissions?: string;
  }

  type PartialGuildMember = Omit<GuildMember, "user">;

  interface MentionedUser extends User {
    member?: PartialGuildMember;
  }

  interface Emoji {
    id: string | null;
    name: string | null;
    roles?: string[];
    user?: User;
    require_colons?: boolean;
    managed?: boolean;
    animated?: boolean;
    available?: boolean;
    version?: string;
  }

  type PartialEmoji = Pick<Emoji, "id" | "name"> & Partial<Emoji>;

  interface Role {
    id: string;
    name: string;
    description: string | null;
    color: number;
    colors: RoleColors;
    hoist: boolean;
    icon?: string | null;
    unicode_emoji?: string | null;
    position: number;
    permissions: string;
    managed: boolean;
    mentionable: boolean;
    flags?: number;
    tags?: RoleTags;
    version?: string;
  }

  interface RoleColors {
    primary_color: number;
    secondary_color: number | null;
    tertiary_color: number | null;
  }

  interface RoleTags {
    bot_id?: string;
    integration_id?: string;
    premium_subscriber?: null;
    subscription_listing_id?: string;
    available_for_purchase?: null;
    guild_connections?: null;
  }

  interface Sticker {
    id: string;
    pack_id?: string;
    name: string;
    description: string | null;
    tags: string;
    type: number;
    format_type: number;
    available?: boolean;
    guild_id?: string;
    user?: User;
    sort_value?: number;
    version?: string;
  }

  interface StickerItem {
    id: string;
    name: string;
    format_type: number;
  }

  interface SoundboardSound {
    sound_id: string;
    name: string;
    volume: number;
    emoji_id: string | null;
    emoji_name: string | null;
    guild_id?: string;
    available: boolean;
    user?: User;
    user_id?: string;
  }

  interface Attachment {
    id: string;
    filename: string;
    title?: string;
    description?: string;
    content_type?: string;
    size: number;
    url: string;
    proxy_url: string;
    height?: number | null;
    width?: number | null;
    content_scan_version?: number;
    placeholder_version?: number;
    placeholder?: string;
    ephemeral?: boolean;
    duration_secs?: number;
    waveform?: string;
    flags?: number;
    is_clip?: boolean;
    is_thumbnail?: boolean;
    is_remix?: boolean;
    is_spoiler?: boolean;
    clip_created_at?: string;
    clip_participants?: User[];
    application?: PartialApplication | null;
  }

  interface PartialApplication {
    id: string;
    name: string;
    description: string;
    icon: string | null;
    cover_image?: string;
    splash?: string;
    type: number | null;
    flags: number;
    [key: string]: unknown;
  }

  interface Embed {
    title?: string;
    type?: string;
    description?: string;
    url?: string;
    timestamp?: string;
    color?: number;
    footer?: EmbedFooter;
    image?: EmbedMedia;
    thumbnail?: EmbedMedia;
    video?: EmbedMedia;
    provider?: EmbedProvider;
    author?: EmbedAuthor;
    fields?: EmbedField[];
    reference_id?: string;
    content_scan_version?: number;
    flags?: number;
  }

  interface EmbedMedia {
    url: string;
    proxy_url?: string;
    height?: number;
    width?: number;
    flags?: number;
    description?: string;
    content_type?: string;
    content_scan_metadata?: ContentScanMetadata;
    placeholder_version?: number;
    placeholder?: string;
  }

  interface EmbedProvider {
    name?: string;
    url?: string;
  }

  interface EmbedAuthor {
    name: string;
    url?: string;
    icon_url?: string;
    proxy_icon_url?: string;
  }

  interface EmbedFooter {
    text: string;
    icon_url?: string;
    proxy_icon_url?: string;
  }

  interface EmbedField {
    name: string;
    value: string;
    inline?: boolean;
  }

  interface ContentScanMetadata {
    flags: number;
    version: number;
  }

  interface Reaction {
    count: number;
    count_details: ReactionCountDetails;
    me: boolean;
    me_burst: boolean;
    emoji: PartialEmoji;
    burst_colors: string[];
  }

  interface ReactionCountDetails {
    normal: number;
    burst: number;
  }

  interface MessageActivity {
    type: number;
    party_id?: string;
    name_override?: string;
    icon_override?: string;
  }

  interface MessageCall {
    participants: string[];
    ended_timestamp: string | null;
  }

  interface MessageInteractionMetadata {
    id: string;
    type: number;
    name?: string;
    command_type?: number;
    ephemerality_reason?: number;
    user: User;
    authorizing_integration_owners: Record<string, string>;
    original_response_message_id?: string;
    interacted_message_id?: string;
    triggering_interaction_metadata?: MessageInteractionMetadata;
    target_user?: User;
    target_message_id?: string;
  }

  interface MessageInteraction {
    id: string;
    type: number;
    name: string;
    user: User;
  }

  interface MessageRoleSubscription {
    role_subscription_listing_id: string;
    tier_name: string;
    total_months_subscribed: number;
    is_renewal: boolean;
  }

  interface MessagePurchaseNotification {
    type: number;
    guild_product_purchase: GuildProductPurchase | null;
  }

  interface GuildProductPurchase {
    listing_id: string;
    product_name: string;
  }

  interface MessageGiftInfo {
    emoji?: PartialEmoji;
    sound?: { id: string };
  }

  interface MessageReference {
    type?: number;
    message_id?: string;
    channel_id: string;
    guild_id?: string;
  }

  interface MessageSnapshot {
    message: SnapshotMessage;
  }

  interface SnapshotMessage {
    content: string;
    timestamp: string;
    edited_timestamp: string | null;
    mentions: User[];
    mention_roles: string[];
    attachments: Attachment[];
    embeds: Embed[];
    type: number;
    flags: number;
    components?: Component[];
    resolved?: ResolvedData;
    sticker_items?: StickerItem[];
    soundboard_sounds?: SoundboardSound[];
  }

  interface Poll {
    question: PollMedia;
    answers: PollAnswer[];
    expiry: string | null;
    allow_multiselect: boolean;
    layout_type: number;
    results?: PollResults;
  }

  interface PollMedia {
    text?: string;
    emoji?: PartialEmoji;
  }

  interface PollAnswer {
    answer_id: number;
    poll_media: PollMedia;
  }

  interface PollResults {
    is_finalized: boolean;
    answer_counts: PollAnswerCount[];
  }

  interface PollAnswerCount {
    id: number;
    count: number;
    me_voted: boolean;
  }

  interface Potion {
    used_by: string;
    type: number;
    emoji: PartialEmoji[];
    created_at: string;
  }

  interface SharedClientTheme {
    colors: string[];
    gradient_angle: number;
    base_mix: number;
    base_theme?: number | null;
  }

  interface IntegrationApplication {
    id: string;
    name: string;
    description: string;
    icon: string | null;
    cover_image?: string;
    splash?: string;
    type: number | null;
    primary_sku_id?: string;
    bot?: User;
    deeplink_uri?: string | null;
    third_party_skus?: ApplicationSku[];
    role_connections_verification_url?: string | null;
    connection_entrypoint_url?: string;
    is_verified: boolean;
    is_discoverable: boolean;
    is_monetized: boolean;
    parent_id?: string;
  }

  interface ApplicationSku {
    id: string | null;
    sku: string | null;
    distributor: string;
  }

  interface Channel {
    id: string;
    type: number;
    guild_id?: string;
    position?: number;
    permission_overwrites?: PermissionOverwrite[];
    name?: string | null;
    topic?: string | null;
    nsfw?: boolean;
    last_message_id?: string | null;
    last_pin_timestamp?: string | null;
    bitrate?: number;
    user_limit?: number;
    rate_limit_per_user?: number;
    recipients?: User[];
    recipient_flags?: number;
    icon?: string | null;
    nicks?: ChannelNick[];
    managed?: boolean;
    blocked_user_warning_dismissed?: boolean;
    safety_warnings?: SafetyWarning[];
    application_id?: string;
    owner_id?: string;
    owner?: GuildMember | null;
    parent_id?: string | null;
    rtc_region?: string | null;
    video_quality_mode?: number;
    total_message_sent?: number;
    message_count?: number;
    member_count?: number;
    member_ids_preview?: string[];
    thread_metadata?: ThreadMetadata;
    member?: ThreadMember;
    default_auto_archive_duration?: number | null;
    default_thread_rate_limit_per_user?: number;
    permissions?: string;
    flags?: number;
    available_tags?: ForumTag[];
    applied_tags?: string[];
    default_reaction_emoji?: DefaultReaction | null;
    default_forum_layout?: number;
    default_sort_order?: number | null;
    default_tag_setting?: string;
    icon_emoji?: IconEmoji | null;
    theme_color?: number | null;
    is_message_request?: boolean;
    is_message_request_timestamp?: string | null;
    is_spam?: boolean;
    status?: string | null;
    hd_streaming_until?: string | null;
    hd_streaming_buyer_id?: string | null;
    linked_lobby?: LinkedLobby | null;
    is_linkable?: boolean;
    is_viewable_and_writeable_by_all_members?: boolean;
    template?: string;
    version?: string;
  }

  interface PartialChannel {
    id: string;
    type: number;
    name: string | null;
    recipients?: User[];
    icon?: string | null;
    guild_id?: string | null;
  }

  interface PermissionOverwrite {
    id: string;
    type: number;
    allow: string;
    deny: string;
  }

  interface ChannelNick {
    id: string;
    nick: string;
  }

  interface SafetyWarning {
    id: string;
    type: number;
    expiry: string;
    dismiss_timestamp: string | null;
  }

  interface ThreadMetadata {
    archived: boolean;
    auto_archive_duration: number;
    archive_timestamp: string;
    locked: boolean;
    invitable?: boolean;
    create_timestamp?: string | null;
  }

  interface ThreadMember {
    id?: string;
    user_id?: string;
    join_timestamp: string;
    flags: number;
    muted?: boolean;
    mute_config?: MuteConfig | null;
    member?: GuildMember;
  }

  interface MuteConfig {
    end_time?: string | null;
    selected_time_window?: number;
  }

  interface ForumTag {
    id: string;
    name: string;
    moderated: boolean;
    emoji_id: string | null;
    emoji_name: string | null;
  }

  interface DefaultReaction {
    emoji_id: string | null;
    emoji_name: string | null;
  }

  interface IconEmoji {
    id: string | null;
    name: string | null;
  }

  interface LinkedLobby {
    application_id: string;
    lobby_id: string;
    linked_by: string;
    linked_at: string;
    require_application_authorization: boolean;
  }

  interface ResolvedData {
    users?: Record<string, User>;
    members?: Record<string, Omit<GuildMember, "user" | "deaf" | "mute">>;
    roles?: Record<string, Role>;
    channels?: Record<
      string,
      Omit<Channel, "permission_overwrites" | "recipients" | "icon" | "application_id" | "managed" | "member">
    >;
    messages?: Record<string, Message>;
    attachments?: Record<string, Attachment>;
  }

  type Component =
    | ActionRow
    | Button
    | StringSelect
    | UserSelect
    | RoleSelect
    | MentionableSelect
    | ChannelSelect
    | Section
    | TextDisplay
    | Thumbnail
    | MediaGallery
    | FileComponent
    | Separator
    | ContentInventoryEntryComponent
    | Container
    | CheckpointCard;

  interface ActionRow {
    type: 1;
    id?: number;
    components: Component[];
  }

  interface Button {
    type: 2;
    id?: number;
    style: number;
    label?: string;
    emoji?: PartialEmoji;
    custom_id?: string;
    sku_id?: string;
    url?: string;
    disabled?: boolean;
  }

  interface SelectBase {
    id?: number;
    custom_id: string;
    placeholder?: string;
    min_values?: number;
    max_values?: number;
    required?: boolean;
    disabled?: boolean;
  }

  interface StringSelect extends SelectBase {
    type: 3;
    options: SelectOption[];
  }

  interface SelectOption {
    label: string;
    value: string;
    description?: string;
    emoji?: PartialEmoji;
    default?: boolean;
  }

  interface UserSelect extends SelectBase {
    type: 5;
    default_values?: SelectDefaultValue[];
  }

  interface RoleSelect extends SelectBase {
    type: 6;
    default_values?: SelectDefaultValue[];
  }

  interface MentionableSelect extends SelectBase {
    type: 7;
    default_values?: SelectDefaultValue[];
  }

  interface ChannelSelect extends SelectBase {
    type: 8;
    channel_types?: number[];
    default_values?: SelectDefaultValue[];
  }

  interface SelectDefaultValue {
    id: string;
    type: string;
  }

  interface Section {
    type: 9;
    id?: number;
    components: TextDisplay[];
    accessory: Thumbnail | Button;
  }

  interface TextDisplay {
    type: 10;
    id?: number;
    content: string;
  }

  interface Thumbnail {
    type: 11;
    id?: number;
    media: UnfurledMediaItem;
    description?: string | null;
    spoiler?: boolean;
  }

  interface MediaGallery {
    type: 12;
    id?: number;
    items: MediaGalleryItem[];
  }

  interface MediaGalleryItem {
    media: UnfurledMediaItem;
    description?: string | null;
    spoiler?: boolean;
  }

  interface FileComponent {
    type: 13;
    id?: number;
    file: UnfurledMediaItem;
    spoiler?: boolean;
    name: string;
    size: number;
  }

  interface Separator {
    type: 14;
    id?: number;
    divider?: boolean;
    spacing?: number;
  }

  interface ContentInventoryEntryComponent {
    type: 16;
    id?: number;
    content_inventory_entry: Record<string, unknown>;
  }

  interface Container {
    type: 17;
    id?: number;
    components: Component[];
    accent_color?: number | null;
    spoiler?: boolean;
  }

  interface CheckpointCard {
    type: 20;
    id?: number;
    checkpoint_data: Record<string, unknown>;
  }

  interface UnfurledMediaItem {
    id?: string;
    url: string;
    proxy_url?: string;
    height?: number | null;
    width?: number | null;
    flags?: number;
    content_type?: string;
    content_scan_metadata?: ContentScanMetadata;
    placeholder_version?: number;
    placeholder?: string;
    loading_state?: number;
    attachment_id?: string;
  }

  interface Message {
    id: string;
    channel_id: string;
    lobby_id?: string;
    author: User;
    content: string;
    timestamp: string;
    edited_timestamp: string | null;
    tts: boolean;
    mention_everyone: boolean;
    mentions: User[];
    mention_roles: string[];
    mention_channels?: PartialChannel[];
    attachments: Attachment[];
    embeds: Embed[];
    reactions?: Reaction[];
    nonce?: number | string;
    pinned: boolean;
    webhook_id?: string;
    type: number;
    activity?: MessageActivity;
    application?: IntegrationApplication;
    application_id?: string;
    flags: number;
    message_reference?: MessageReference;
    referenced_message?: Message | null;
    message_snapshots?: MessageSnapshot[];
    call?: MessageCall;
    interaction?: MessageInteraction;
    interaction_metadata?: MessageInteractionMetadata;
    resolved?: ResolvedData;
    thread?: Channel;
    role_subscription_data?: MessageRoleSubscription;
    purchase_notification?: MessagePurchaseNotification;
    gift_info?: MessageGiftInfo;
    components: Component[];
    sticker_items?: StickerItem[];
    stickers?: Sticker[];
    poll?: Poll;
    changelog_id?: string;
    soundboard_sounds?: SoundboardSound[];
    potions?: Potion[];
    shared_client_theme?: SharedClientTheme;
  }

  interface GatewayMessage extends Message {
    channel_type: number;
    guild_id?: string;
    member?: PartialGuildMember;
    mentions: MentionedUser[];
    metadata?: Record<string, string>;
    moderation_metadata?: Record<string, string>;
  }

  interface MessageDelete {
    id: string;
    channel_id: string;
    guild_id?: string;
  }

  interface GatewayGuild {
    id: string;
    emojis?: Emoji[];
    channels?: Channel[];
  }

  interface GuildEmojisUpdate {
    guild_id: string;
    emojis: Emoji[];
  }

  interface MessageDeleteBulk {
    ids: string[];
    channel_id: string;
    guild_id?: string;
  }

  const sig: unique symbol;

  interface Sig<P> {
    readonly [sig]: P;
  }

  interface Ready {
    v: number;
    user: CurrentUser;
    session_id: string;
  }

  interface GatewayPayloads {
    ready: Ready;
    userUpdate: CurrentUser;
    messageCreate: GatewayMessage;
    messageUpdate: GatewayMessage;
    messageDelete: MessageDelete;
    messageDeleteBulk: MessageDeleteBulk;
    guildCreate: GatewayGuild;
    guildEmojisUpdate: GuildEmojisUpdate;
  }

  interface VoiceStateUpdate {
    guild_id: string | null;
    channel_id: string | null;
    self_mute: boolean;
    self_deaf: boolean;
    self_video?: boolean;
    flags?: number;
    preferred_region?: string | null;
    preferred_regions?: string[];
    [key: string]: unknown;
  }

  interface GatewaySendPayloads {
    3: Record<string, unknown>;
    4: VoiceStateUpdate;
  }

  interface GatewaySendApi {
    onSend<Op extends keyof GatewaySendPayloads>(
      op: Op,
      handler: (payload: GatewaySendPayloads[Op]) => GatewaySendPayloads[Op] | false | void
    ): Remover;
    onSend<P = unknown>(
      op: number,
      handler: (payload: P) => P | false | void
    ): Remover;
  }

  type Gateway = GatewaySendApi & { readonly [E in keyof GatewayPayloads]: Sig<GatewayPayloads[E]> } & {
    readonly [event: string]: Sig<unknown> | undefined;
  };

  interface Hooks<P> {
    before?(payload: P): P | false | void;
    after?(payload: P, ok: boolean): void;
  }

  interface Log {
    debug(...args: unknown[]): void;
    info(...args: unknown[]): void;
    warn(...args: unknown[]): void;
    error(...args: unknown[]): void;
  }

  interface Storage {
    get<T = unknown>(key: string): T | undefined;
    set(key: string, value: unknown): void;
    delete(key: string): void;
    keys(): string[];
  }

  interface SpecBase {
    title: string;
    description?: string;
  }

  type SettingSpec =
    | (SpecBase & { type: "switch"; default?: boolean; onChange?(value: boolean): void })
    | (SpecBase & {
        type: "text";
        default?: string;
        multiline?: boolean;
        onChange?(value: string): void;
      })
    | (SpecBase & { type: "secret"; default?: string; onChange?(value: string): void })
    | (SpecBase & {
        type: "select";
        options: readonly { value: string; label?: string }[];
        default?: string;
        onChange?(value: string): void;
      })
    | (SpecBase & {
        type: "multiselect";
        options: readonly { value: string; label?: string }[];
        default?: readonly string[];
        onChange?(value: string[]): void;
      })
    | (SpecBase & { type: "number"; default?: number; onChange?(value: number): void })
    | (SpecBase & { type: "button"; onPress(): void })
    | (SpecBase & { type: "notice"; variant?: "danger" });

  type SettingValue<S> = S extends { type: "switch" }
    ? boolean
    : S extends { type: "select"; options: readonly { value: infer V }[] }
      ? V
      : S extends { type: "multiselect"; options: readonly { value: infer V }[] }
      ? V[]
      : S extends { type: "text" | "secret" }
      ? string
      : S extends { type: "number" }
        ? number
        : never;

  type SettingValues<S> = {
    readonly [K in keyof S as S[K] extends { type: "button" | "select" | "switch" | "notice" } ? never : K]: SettingValue<S[K]>;
  } & {
    -readonly [K in keyof S as S[K] extends { type: "select" | "switch" } ? K : never]: SettingValue<S[K]>;
  };

  interface Settings {
    define<const S extends Record<string, SettingSpec>>(schema: S): SettingValues<S>;
    requestRestart(): void;
    cancelRestart(): void;
  }

  interface Api {
    readonly gateway: Gateway;
    on<P>(sig: Sig<P>, listener: (payload: P) => void): void;
    hook<P>(sig: Sig<P>, hooks: Hooks<P>): void;
    dispatch<P>(sig: Sig<P>, payload: Partial<P>): boolean;
    enqueue<P>(sig: Sig<P>, payload: Partial<P>): void;
    readonly messages: Messages;
    readonly ui: Ui;
    readonly platform: Platform;
    readonly commands: Commands;
    readonly log: Log;
    readonly storage: Storage;
    readonly settings: Settings;
    readonly stores: Stores;
    onUnload(cleanup: () => void): void;
    onAccountSwitch(handler: (userId: string) => void): void;
    fetch(url: string, init?: FetchInit): Promise<FetchResponse>;
    sleep(ms: number): Promise<void>;
    readonly discord: Discord;
    readonly bridge: Bridge;
    readonly native?: Native;
    readonly themes?: Themes;
    readonly spotify?: Spotify;
    readonly fonts?: Fonts;
  }

  interface Spotify {
    keepPlayingInVoice?(): Remover;
    keepActivityWhenIdle?(): Remover;
  }

  interface Fonts {
    supported(): boolean;
    list(): string[];
    set(fonts: { main?: string; mono?: string }): void;
    clear(): void;
  }

  interface InstalledTheme {
    id: string;
    name: string;
    description?: string;
    authors: string[];
    active: boolean;
  }

  interface Themes {
    supported(): boolean;
    list(): InstalledTheme[];
    apply(id: string): void;
    setCss(css: string): boolean;
    reload(): boolean;
    quickCss(): string;
    clear(): void;
    openThemesDir(): void;
  }

  interface Manifest {
    description: string;
    version: string;
    author: string;
    platform?: PluginPlatform | readonly PluginPlatform[];
    enabled?: false;
    warning?: string;
    unlisted?: true;
    minVelacord?: string;
    restart?: true;
    permissions?: Permission[];
  }

  type Permission = "gateway" | "discord" | "http" | "messages" | "gateway-send" | "hooks" | "native";

  type Platform = "android" | "ios" | "windows" | "linux" | "macos";
  type PluginPlatform = "mobile" | "desktop" | Platform
    | `${Platform}-${"x86" | "arm" | "i686" | "x86_64" | "armv7" | "arm64" | "aarch64"}`;

  interface Native {
    load(url: string, sha256: string): Promise<number>;
    call(library: number, name: string, arg?: string): string | undefined;
  }

  interface Bridge {
    invoke(
      moduleId: number,
      methodId: number,
      args?: Record<string, unknown>,
      body?: string
    ): boolean;
  }

  interface AuthorizeOptions {
    clientId: string;
    redirectUri: string;
    scopes?: string[];
    responseType?: string;
  }

  interface RequestFilter {
    method?: string;
    pathPrefix?: string;
    pathSuffix?: string;
    pathIncludes?: string;
  }

  interface InterceptedRequest {
    readonly method: string;
    readonly path: string;
    readonly body: string;
    json<T = unknown>(): T | null;
  }

  type RequestHookResult =
    | false
    | { body: string | object }
    | { response: { status?: number; body?: string | object } }
    | void;

  interface InterceptedResponse {
    readonly method: string;
    readonly path: string;
    readonly status: number;
    readonly body: string;
    json<T = unknown>(): T | null;
  }

  type ResponseHookResult = { status?: number; body?: string | object } | void;

  interface Discord {
    authorize(options: AuthorizeOptions): Promise<string>;
    onRequest(
      filter: RequestFilter,
      handler: (req: InterceptedRequest) => RequestHookResult | Promise<RequestHookResult>
    ): Remover;
    onResponse(
      filter: RequestFilter,
      handler: (res: InterceptedResponse) => ResponseHookResult | Promise<ResponseHookResult>
    ): Remover;
    me(): Promise<CurrentUser | null>;
    command<T = unknown>(name: string, args?: Record<string, unknown>): Promise<T>;
    request(path: string, init?: FetchInit): Promise<FetchResponse>;
    get(path: string, init?: FetchInit): Promise<FetchResponse>;
    delete(path: string, init?: FetchInit): Promise<FetchResponse>;
    post(path: string, body?: string | object, init?: FetchInit): Promise<FetchResponse>;
    put(path: string, body?: string | object, init?: FetchInit): Promise<FetchResponse>;
    patch(path: string, body?: string | object, init?: FetchInit): Promise<FetchResponse>;
  }

  interface LocalOptions {
    author?: string;
    guildId?: string;
    embeds?: Embed[];
  }

  interface SendAttachment {
    id: string;
    filename: string;
    uploaded_filename?: string;
    description?: string;
    [key: string]: unknown;
  }

  interface SendPayload {
    content?: string;
    attachments?: SendAttachment[];
    [key: string]: unknown;
  }

  interface Messages {
    addLocal(channelId: string, content: string, options?: LocalOptions): string;
    updateLocal(message: Partial<Message> & { id: string; channel_id: string }): boolean;
    deleteLocal(channelId: string, id: string): boolean;
    onSend(interceptor: (text: string, ctx: UiContext) => string | false | void): Remover;
    onEmojiPick(handler: (emojiId: string, ctx: UiContext) => string | void): Remover;
    onStickerPick(handler: (stickerId: string, ctx: UiContext) => boolean | void): Remover;
  }

  interface UiContext {
    channelId: string | null;
    currentUserId: string | null;
    reply(text: string): string;
  }

  interface MessageContext extends UiContext {
    messageId: string;
    message?: Message;
  }

  interface MenuContext {
    target: "user" | "channel" | "guild";
    id: string;
    userId?: string;
    channelId?: string;
    guildId?: string;
    currentUserId: string | null;
  }

  type NodeMatch = string | { exact: string } | { prefix: string };

  interface NodeInfo {
    readonly id: number;
    readonly kind: string | null;
    readonly accessibilityId: string | null;
    readonly parent: number | null;
    readonly children: number[];
    readonly sheet: number | null;
    readonly list: number | null;
    readonly on: string[];
  }

  interface MountNode {
    kind?: string;
    props?: Record<string, unknown>;
    children?: MountNode[];
    onPress?(): void;
    onDismiss?(): void;
  }

  interface MountOptions {
    before?: "start" | "end" | number;
  }

  interface ViewEvent {
    readonly node: number;
    readonly event: string;
    readonly payload: unknown;
    readonly accessibilityId: string | null;
    readonly messageId?: string;
    readonly channelId?: string | null;
    readonly currentUserId?: string | null;
    readonly message?: Message;
    readonly press?: (action: string) => void;
  }

  interface PropPatchOptions {
    target?: "node" | "sheet" | "list";
    once?: boolean;
    timeoutMs?: number;
  }

  interface ProfileContext extends UiContext {
    userId?: string;
  }

  type RenderedIcon = { color?: number; uri?: string; radius?: number } & (
    | { svg: string }
    | { frames: string[]; frameMs?: number }
  );

  type Rendered =
    | string
    | {
        text?: string;
        color?: number;
        tint?: number;
        textColor?: number;
        icons?: RenderedIcon[];
        markup?: boolean;
      }
    | null
    | undefined
    | false;

  interface Remover {
    (): void;
    update?(id?: string): void;
  }

  interface ProfileAction {
    label: string;
    danger?: boolean;
    color?: number;
    onPress?(): void;
  }

  type ProfileBlock =
    | { type: "text"; text: string; title?: string; color?: number }
    | {
        type: "entry";
        avatar?: string;
        title: string;
        subtitle?: string;
        text: string;
        badges?: string[];
        images?: string[];
        actions?: ProfileAction[];
        side?: ProfileAction[];
        onLongPress?(): void;
      }
    | {
        type: "input";
        placeholder?: string;
        onSubmit(text: string): void;
        sendButton?: boolean;
      }
    | { type: "button"; label: string; danger?: boolean; onPress(): void }
    | { type: "buttons"; buttons: ProfileAction[] };

  interface UserPanel {
    image?: string;
    title: string;
    subtitle?: string;
    progress?: { value: number; start?: string; end?: string };
    buttons?: UserPanelButton[];
  }

  interface UserPanelButton {
    label: string;
    icon?: string;
    active?: boolean;
    onPress(): void;
  }

  interface UserPanelHandle {
    (): void;
    update(panel: UserPanel | null): void;
  }

  type Icon = string;

  interface ButtonOptions {
    icon: Icon;
    label: string;
    tint?: number;
    priority?: number;
    onPress(ctx: UiContext): void;
  }

  interface ButtonPatch {
    icon?: Icon;
    label?: string;
    tint?: number | null;
  }

  interface ButtonRemover {
    (): void;
    update(patch: ButtonPatch): void;
  }

  interface PageButton {
    label: string;
    icon?: Icon;
    danger?: boolean;
    onPress(): void;
  }

  type PageSection =
    | { type: "code"; title?: string; text: string; monospace?: boolean; highlight?: boolean }
    | { type: "text"; title?: string; text: string }
    | { type: "buttons"; title?: string; buttons: PageButton[] };

  interface PageHandle {
    close(): void;
  }

  interface NotifyOptions {
    title: string;
    body?: string;
    icon?: Icon;
    accent?: number;
    durationMs?: number;
    onPress?(): void;
    image?: string;
    imageShape?: "circle" | "square";
  }

  interface Ui {
    addHeaderButton(options: ButtonOptions): ButtonRemover;
    addComposerButton(options: ButtonOptions): ButtonRemover;
    addAccountButton(options: ButtonOptions): ButtonRemover;
    addMessageAccessory(options: {
      placement?: "content" | "header";
      priority?: number;
      render(ctx: MessageContext): Rendered | Promise<Rendered>;
    }): Remover;
    addMemberDecoration?(options: {
      priority?: number;
      render(ctx: { userId: string }): Rendered;
    }): Remover;
    addChannelDecoration?(options: {
      priority?: number;
      side?: "start" | "leading" | "end";
      render(ctx: { channelId: string }): Rendered;
    }): Remover;
    addMessageHeaderDecoration?(options: {
      priority?: number;
      render(ctx: { userId: string }): Rendered;
    }): Remover;
    addServerTooltip?(options: {
      priority?: number;
      render(ctx: { guildId: string }): Rendered | Rendered[];
    }): Remover & {
      isLatest?(guildId: string): boolean;
    };
    addServerListButton?(options: { label: string; onPress(): void }): ButtonRemover;
    addMessageAction(options: {
      label: string;
      icon?: Icon;
      danger?: boolean;
      priority?: number;
      visible?(ctx: MessageContext): boolean | Promise<boolean>;
      onPress?(ctx: MessageContext): void;
      children?: { label: string; icon?: Icon; danger?: boolean; onPress(ctx: MessageContext): void }[];
    }): Remover;
    addMenuAction?(options: {
      target: "user" | "channel" | "guild";
      label: string;
      icon?: Icon;
      danger?: boolean;
      priority?: number;
      visible?(ctx: MenuContext): boolean | Promise<boolean>;
      onPress?(ctx: MenuContext): void;
      children?: { label: string; icon?: Icon; danger?: boolean; onPress(ctx: MenuContext): void }[];
      relabel?(ctx: MenuContext): (string | { label: string; icon?: Icon; danger?: boolean })[];
    }): Remover;
    addProfileSection(options: {
      title: string;
      priority?: number;
      render(ctx: ProfileContext): Rendered | Promise<Rendered>;
    }): Remover;
    addProfileTab(options: {
      title: string;
      priority?: number;
      render(ctx: ProfileContext): ProfileBlock[] | Promise<ProfileBlock[]>;
    }): Remover;
    choose(options: {
      title?: string;
      message?: string;
      options?: (string | { label: string; icon?: Icon; danger?: boolean })[];
    }): Promise<number>;
    showSheet(options: {
      title?: string;
      text: string;
      monospace?: boolean;
      highlight?: boolean;
      options?: (string | { label: string; icon?: Icon; danger?: boolean })[];
    }): Promise<number>;
    openPage(options: { title: string; sections: PageSection[] }): PageHandle;
    hide(accessibilityId: string): Remover;
    hideCount?(count: "friendRequests" | "messageRequests"): Remover;
    disableCallIdle?(timer: "dmCall" | "guildAfk"): Remover;
    unlockAvatarViewer?(): Remover;
    unlockStreamQuality?(): Remover;
    collapseChannels?(): Remover;
    stayAfterForward?(): Remover;
    addShortcut?(options: {
      key: string;
      ctrl?: boolean;
      shift?: boolean;
      alt?: boolean;
      run(): void;
    }): Remover;
    onEvent(
      event: string,
      handler: (ev: ViewEvent) => boolean | void,
      options?: { intercept?: boolean }
    ): Remover;
    dispatch(node: number, event: string, payload?: Record<string, unknown>): boolean;
    onNode(match: NodeMatch, handler: (node: NodeInfo) => void): Remover;
    patchProps(
      match: NodeMatch,
      patch: { addOn?: string[]; [prop: string]: unknown },
      options?: PropPatchOptions
    ): Remover;
    update(node: number, props: Record<string, unknown>): void;
    find(match: NodeMatch): number[];
    findDown(root: number, match: NodeMatch, maxDepth?: number): number | null;
    node(id: number): NodeInfo | null;
    root(): number | null;
    mount(parentId: number | "root", node: MountNode, options?: MountOptions): Remover;
    notify(options: NotifyOptions): () => void;
    disableHaptics?(): Remover;
    importFont?(): Promise<boolean>;
    setDefaultFont?(selection: "discord" | "system" | "imported"): Promise<boolean>;
    restart?(): void;
    addUserPanel(panel: UserPanel): UserPanelHandle;
    patchView?(name: string, patch: ViewPatch): ViewPatchHandle;
    copy(text: string): void;
    openUrl?(url: string): void;
    toast(text: string): void;
  }

  interface ViewPatch {
    before?: Rendered;
    after?: Rendered;
    hidden?: boolean;
  }

  interface ViewPatchHandle {
    (): void;
    update(patch: ViewPatch): void;
  }

  interface CommandInfo {
    name: string;
    description: string;
    plugin: string;
  }

  interface CommandOption {
    name: string;
    description?: string;
    type?:
      | "text"
      | "string"
      | "integer"
      | "number"
      | "boolean"
      | "user"
      | "channel"
      | "role"
      | "mentionable"
      | "attachment";
    required?: boolean;
    choices?: { name: string; value: string | number }[];
    minValue?: number;
    maxValue?: number;
    minLength?: number;
    maxLength?: number;
    channelTypes?: number[];
    autocomplete?(
      typed: string,
      ctx: CommandContext,
    ): CommandSuggestion[] | Promise<CommandSuggestion[]>;
  }

  interface CommandSuggestion {
    name: string;
    value: string | number;
  }

  interface Subcommand {
    name: string;
    description?: string;
    options?: CommandOption[];
  }

  interface SubcommandGroup {
    name: string;
    description?: string;
    subcommands: Subcommand[];
  }

  interface CommandFile {
    filename: string;
    contentType: string;
    data: Uint8Array;
  }

  interface CommandContext extends UiContext {
    options?: Record<string, string | number | boolean | CommandFile>;
    subcommand?: string[];
  }

  interface Commands {
    register(options: {
      name: string;
      description?: string;
      icon?: Icon;
      options?: CommandOption[];
      subcommands?: (Subcommand | SubcommandGroup)[];
      execute(
        args: string,
        ctx: CommandContext,
      ): string | { content: string } | void | Promise<unknown>;
    }): Remover;
    list(): CommandInfo[];
  }

  interface Stores {
    sql<Row = Record<string, unknown>>(query: string, ...args: unknown[]): Promise<Row[]>;
  }

  interface FetchInit {
    method?: string;
    headers?: Record<string, string>;
    body?: string | object;
  }

  interface FetchResponse {
    readonly status: number;
    readonly ok: boolean;
    text(): string;
    json<T = unknown>(): T;
  }
}

declare const phoenix: Phoenix.Api;

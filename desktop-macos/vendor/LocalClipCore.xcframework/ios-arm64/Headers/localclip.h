#ifndef LOCALCLIP_H
#define LOCALCLIP_H

#ifdef __cplusplus
extern "C" {
#endif

#include <stdint.h>
#include <stddef.h>

/* Opaque handle to a running LocalClip node. */
typedef struct LcNode LcNode;

/* Initialize the Rust core's logging. Safe to call repeatedly. */
void lc_init_logging(void);

/* Generate a fresh random group code. Free with lc_string_free. */
char *lc_generate_group_code(void);

/* Start a node. Returns NULL on failure.
 * port = 0 picks an ephemeral TCP port. */
LcNode *lc_node_start(const char *device_id,
                      const char *device_name,
                      const char *group_code,
                      uint16_t port);

/* Stop and free a node. */
void lc_node_free(LcNode *node);

/* Broadcast a text clipboard update. */
void lc_node_broadcast_text(LcNode *node, const char *text);

/* Broadcast an image clipboard update.
 * format: NUL-terminated tag, e.g. "png".
 * data/data_len: raw image bytes (copied before return). */
void lc_node_broadcast_image(LcNode *node,
                             const char *format,
                             uint32_t width,
                             uint32_t height,
                             const uint8_t *data,
                             size_t data_len);

/* The TCP port the node is actually listening on. Persist and reuse it as the
 * `port` arg on the next start for stable reconnects. */
uint16_t lc_node_listen_port(LcNode *node);

/* Kick a device: refuse/drop its connection and stop syncing with it. */
void lc_node_block_device(LcNode *node, const char *device_id);

/* Reverse lc_node_block_device. */
void lc_node_unblock_device(LcNode *node, const char *device_id);

/* Poll the next pending event as a JSON string, or NULL if none.
 * Caller frees the returned string with lc_string_free. */
char *lc_node_poll_event(LcNode *node);

/* Snapshot of currently-known peers as a JSON array string.
 * Caller frees with lc_string_free. */
char *lc_node_peers_json(LcNode *node);

/* Free a string returned by any lc_* function above. */
void lc_string_free(char *s);

/* ---- v0.5.0 (plan 4.7). Every char * returned below is freed with
 * lc_string_free. Blocking calls belong on a background thread. ---- */

/* Start a node from configuration JSON: device_id, name, code (required);
 * port, platform, app_version, paused, dial_all, blocked (array of ids),
 * discovery ("builtin" | "external"). Returns NULL on failure. */
LcNode *lc_node_start_v2(const char *config_json);

/* A local copy (call for every one, also with nobody online; not for
 * sensitive content). Image bytes are copied before return. */
void lc_node_set_latest_local_text(LcNode *node, const char *text);
void lc_node_set_latest_local_image(LcNode *node,
                                    const char *format,
                                    uint32_t width,
                                    uint32_t height,
                                    const uint8_t *data,
                                    size_t data_len);

/* Remote content was written to the clipboard. meta_json: source,
 * source_instance, source_seq, age_ms. The content is the one last received
 * or fetched with that source/source_seq (otherwise logged and ignored). */
void lc_node_set_latest_applied(LcNode *node, const char *meta_json);

/* Forget the current clip (group switch, pause). */
void lc_node_invalidate_latest(LcNode *node);

/* Blocking: foreground pull. known_json: JSON array of device ids.
 * Returns PullResult JSON (metadata only). */
char *lc_node_foreground_pull(LcNode *node, const char *known_json, uint32_t deadline_ms);

/* Blocking: fetch one clip's content. Returns FetchResult JSON: "result"
 * plus "payload" (image data base64). */
char *lc_node_fetch_latest(LcNode *node,
                           const char *from,
                           const char *source,
                           uint64_t source_seq,
                           uint32_t timeout_ms);

/* Pure: DecideInput JSON -> Decision JSON (or {"error":...}). */
char *lc_sync_decide(const char *input_json);

/* Blocking (about 2 s at most): broadcast, return SendReport JSON or
 * {"error":"too_large",...}. sensitive = 1: one-off sensitive send. */
char *lc_node_broadcast_text_v2(LcNode *node, const char *text, int32_t sensitive);
char *lc_node_broadcast_image_v2(LcNode *node,
                                 const char *format,
                                 uint32_t width,
                                 uint32_t height,
                                 const uint8_t *data,
                                 size_t data_len,
                                 int32_t sensitive);

/* discovery = "external" (plan 4.6 fallback). found: json
 * {"txt":{...},"addrs":["ip",...],"port":n}, returns 1 if parsed.
 * advertisement: what the host registers (instance_name, service_type,
 * port, txt as [[key, value], ...]). */
int32_t lc_node_external_peer_found(LcNode *node, const char *json);
void lc_node_external_peer_lost(LcNode *node, const char *device_id);
char *lc_node_advertisement(LcNode *node);

/* Test builds only (test-support feature; absent from release libraries):
 * dial addr ("ip:port") directly. Returns 1 if parsed. */
int32_t lc_node_add_test_peer(LcNode *node, const char *addr);

#ifdef __cplusplus
}
#endif

#endif /* LOCALCLIP_H */

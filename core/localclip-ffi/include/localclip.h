#ifndef LOCALCLIP_H
#define LOCALCLIP_H

#ifdef __cplusplus
extern "C" {
#endif

#include <stdint.h>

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

#ifdef __cplusplus
}
#endif

#endif /* LOCALCLIP_H */

#ifndef HOPPIN_UDF_V1_H
#define HOPPIN_UDF_V1_H
#include <stddef.h>
#include <stdint.h>
/* Same OS, architecture, pointer size and C calling convention as the host.
 * All callbacks are required, must not unwind and must honor buffer lifetimes.
 * Metadata is borrowed until unload. Each process result, including errors,
 * is owned by the plugin and receives exactly one release before shutdown.
 * Native libraries are trusted code and run in a dedicated Hoppin process.
 */
typedef struct { const uint8_t *ptr; size_t len; } HoppinUdfBuffer;
typedef struct { int32_t status; HoppinUdfBuffer data; } HoppinUdfResponse;
typedef struct { size_t size; uint32_t abi; } HoppinUdfHeader;
typedef struct {
    HoppinUdfHeader header; /* {sizeof(HoppinUdfApiV1), 1} */
    HoppinUdfBuffer (*metadata)(void);
    void *(*init)(const uint8_t *json, size_t len);
    HoppinUdfResponse (*process)(void *context, const uint8_t *json, size_t len);
    void (*release)(void *context, HoppinUdfBuffer response);
    int32_t (*shutdown)(void *context);
} HoppinUdfApiV1;
#ifdef __cplusplus
extern "C" {
#endif
/* Export with platform-specific visibility (e.g. __declspec(dllexport)). */
const HoppinUdfApiV1 *hoppin_udf_plugin_v1(void);
#ifdef __cplusplus
}
#endif
#endif

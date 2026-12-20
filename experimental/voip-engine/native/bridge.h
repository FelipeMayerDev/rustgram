#pragma once
#include <cstddef>
#include <cstdint>

extern "C" {
using tg_event_callback = void (*)(void *, int, const std::uint8_t *, std::size_t, int, float);
void *tg_engine_create(tg_event_callback callback, void *context);
int tg_engine_start(void *handle, const std::uint8_t *key, bool outgoing, bool enable_p2p, const std::uint8_t *version, std::size_t version_len);
int tg_engine_add_endpoint(void *handle, std::int64_t id, const std::uint8_t *ipv4, std::size_t ipv4_len, const std::uint8_t *ipv6, std::size_t ipv6_len, std::uint16_t port, int kind, const std::uint8_t *tag);
int tg_engine_add_rtc_server(void *handle, const std::uint8_t *host, std::size_t host_len, std::uint16_t port, const std::uint8_t *user, std::size_t user_len, const std::uint8_t *password, std::size_t password_len, bool turn, bool tcp);
int tg_engine_signaling(void *handle, const std::uint8_t *data, std::size_t len);
int tg_engine_mute(void *handle, bool muted);
void tg_engine_stop(void *handle);
void tg_engine_destroy(void *handle);
}

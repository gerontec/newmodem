/* SPDX-License-Identifier: AGPL-3.0-or-later */
/* Pairs from scratch, says a sentence, restarts, and connects with the saved pairing. Only to the address given. */
#include <math.h>
#include <stdio.h>
#include "esp_attr.h"
#include "esp_system.h"
#include "esp_log.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "softbr_a2dp.h"

static const char *TAG = "sentence";
extern const int16_t pcm[] asm("_binary_sentence_pcm_start");
extern const uint8_t pcm_end[] asm("_binary_sentence_pcm_end");

static void on_event(softbr_a2dp_event_t e, uint32_t arg, void *ctx)
{
    static const char *const names[] = {"idle", "scanning", "connecting", "pairing", "configuring", "connected", "streaming"};
    if (e == SOFTBR_A2DP_EVT_STATE && arg < 7) ESP_LOGI(TAG, "state: %s", names[arg]);
    else ESP_LOGI(TAG, "event %d: %lu", e, (unsigned long)arg);
}

static void show(const char *when)
{
    softbr_a2dp_status_t s;
    softbr_a2dp_get_status(&s);
    ESP_LOGI(TAG, "%s: state %d name '%s' bonded %d encrypted %d rate %lu bitpool %u sent %lu dropped %lu underruns %lu reason 0x%02x",
             when, s.state, s.peer_name, s.bonded, s.encrypted, (unsigned long)s.sample_rate, s.bitpool,
             (unsigned long)s.packets_sent, (unsigned long)s.packets_dropped, (unsigned long)s.pcm_underruns, s.last_disconnect_reason);
}

static void silence(int blocks)
{
    static const int16_t none[256];
    while (blocks--) softbr_a2dp_write(none, 256, 44100, 1, 200);
}

static void diagnosis(void)
{
    static char text[12000];
    softbr_a2dp_diag_text(text, sizeof text);
    puts(text);
}

/* Beeps tell by ear which version plays: high ones after the restart. */
static void beeps(int count, float hz)
{
    static int16_t part[256];
    for (int b = 0; b < count; b++) {
        for (int k = 0; k < 40; k++) {
            for (int i = 0; i < 256; i++) part[i] = k < 26 ? (int16_t)(6000 * sinf(6.2831853f * hz * (k * 256 + i) / 44100)) : 0;
            softbr_a2dp_write(part, 256, 44100, 1, 200);
        }
    }
}

static RTC_NOINIT_ATTR uint32_t phase;

void app_main(void)
{
    const bool again = esp_reset_reason() == ESP_RST_SW && phase == 0x50414952;
    phase = 0;
    printf("test: version %d, %s\n", CONFIG_SENTENCE_VERSION, again ? "RECONNECT with the saved pairing" : "PAIR from scratch");
    unsigned b[6];
    if (sscanf(CONFIG_SENTENCE_PEER, "%x:%x:%x:%x:%x:%x", &b[5], &b[4], &b[3], &b[2], &b[1], &b[0]) != 6) return;
    const uint8_t addr[6] = {b[0], b[1], b[2], b[3], b[4], b[5]};
    softbr_a2dp_config_t cfg = SOFTBR_A2DP_CONFIG_DEFAULT();
    cfg.device_name = CONFIG_SENTENCE_NAME;
    cfg.sbc_bitpool = CONFIG_SENTENCE_BITPOOL;
    /* The speaker asks for this, if it shows titles. */
    const softbr_a2dp_track_t track = {.title = CONFIG_SENTENCE_TITLE, .artist = CONFIG_SENTENCE_ARTIST, .track = 1, .tracks = 1,
                                       .duration_ms = (uint32_t)((pcm_end - (const uint8_t *)pcm) / 88.2)};
    ESP_LOGI(TAG, "title: %s", esp_err_to_name(softbr_a2dp_set_track(&track)));
    softbr_a2dp_set_event_cb(on_event, NULL);
    ESP_ERROR_CHECK(softbr_a2dp_init(&cfg));
    esp_err_t err = ESP_FAIL;
    bool good = false;
    for (int i = 1; i <= 4 && !good; i++) {
        if (!again) ESP_LOGI(TAG, "forget all: %s", esp_err_to_name(softbr_a2dp_forget_all()));
        const int64_t t = esp_timer_get_time();
        err = softbr_a2dp_connect_addr(addr);
        ESP_LOGI(TAG, "try %d: %s after %lld ms", i, esp_err_to_name(err), (esp_timer_get_time() - t) / 1000);
        show("connect");
        softbr_a2dp_status_t s;
        softbr_a2dp_get_status(&s);
        good = err == ESP_OK && s.encrypted;
        if (!good) {
            diagnosis();
            if (err == ESP_OK) softbr_a2dp_disconnect();
            vTaskDelay(pdMS_TO_TICKS(5000));
        }
    }
    if (good) {
        ESP_LOGI(TAG, "start: %s", esp_err_to_name(softbr_a2dp_start()));
        const size_t count = ((const int16_t *)pcm_end) - pcm;
        silence(172);
        beeps(CONFIG_SENTENCE_VERSION, again ? 1320 : 660);
        for (size_t at = 0; at < count;) {
            const size_t want = count - at < 256 ? count - at : 256;
            at += softbr_a2dp_write(pcm + at, want, 44100, 1, 200);
            softbr_a2dp_status_t s;
            softbr_a2dp_get_status(&s);
            if (s.state != SOFTBR_A2DP_STREAMING) { show("stopped"); break; }
        }
        silence(172);
        show("said");
        softbr_a2dp_stop();
        softbr_a2dp_disconnect();
        diagnosis();
    }
    if (again || !good) {
        printf("sentence: end\n");
        return;
    }
    printf("test: restart\n");
    vTaskDelay(pdMS_TO_TICKS(5000));
    phase = 0x50414952;
    esp_restart();
}

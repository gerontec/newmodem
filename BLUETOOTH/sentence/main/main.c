/* SPDX-License-Identifier: AGPL-3.0-or-later */
/* Says one sentence on one speaker, whose address is given; never looks for others. */
#include <stdio.h>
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

void app_main(void)
{
    unsigned b[6];
    if (sscanf(CONFIG_SENTENCE_PEER, "%x:%x:%x:%x:%x:%x", &b[5], &b[4], &b[3], &b[2], &b[1], &b[0]) != 6) {
        ESP_LOGE(TAG, "no address given");
        return;
    }
    const uint8_t addr[6] = {b[0], b[1], b[2], b[3], b[4], b[5]};
    softbr_a2dp_config_t cfg = SOFTBR_A2DP_CONFIG_DEFAULT();
    cfg.device_name = CONFIG_SENTENCE_NAME;
    cfg.sbc_bitpool = CONFIG_SENTENCE_BITPOOL;
    softbr_a2dp_set_event_cb(on_event, NULL);
    ESP_ERROR_CHECK(softbr_a2dp_init(&cfg));
    ESP_LOGI(TAG, "radio: %s", softbr_a2dp_backend());
    esp_err_t err = ESP_FAIL;
    for (int i = 1; i <= CONFIG_SENTENCE_TRIES && err != ESP_OK; i++) {
        /* A fresh pairing each time: the speaker is in pairing mode. */
        softbr_a2dp_forget(addr);
        const int64_t t = esp_timer_get_time();
        err = softbr_a2dp_connect_addr(addr);
        ESP_LOGI(TAG, "try %d: %s after %lld ms", i, esp_err_to_name(err), (esp_timer_get_time() - t) / 1000);
        show("connect");
        if (err != ESP_OK) vTaskDelay(pdMS_TO_TICKS(CONFIG_SENTENCE_PAUSE * 1000));
    }
    softbr_a2dp_status_t now;
    softbr_a2dp_get_status(&now);
    if (err == ESP_OK && !now.encrypted) {
        ESP_LOGE(TAG, "the link is not encrypted: no sound is sent");
        softbr_a2dp_disconnect();
        err = ESP_FAIL;
    }
    if (err == ESP_OK) {
        ESP_LOGI(TAG, "start: %s", esp_err_to_name(softbr_a2dp_start()));
        const size_t count = ((const int16_t *)pcm_end) - pcm;
        silence(172);
        for (int n = 1; n <= CONFIG_SENTENCE_TIMES; n++) {
            for (size_t at = 0; at < count;) {
                const size_t want = count - at < 256 ? count - at : 256;
                const size_t done = softbr_a2dp_write(pcm + at, want, 44100, 1, 200);
                softbr_a2dp_status_t s;
                softbr_a2dp_get_status(&s);
                if (s.state != SOFTBR_A2DP_STREAMING) { show("stopped"); break; }
                at += done;
            }
            show("said");
            silence(172);
        }
        softbr_a2dp_stop();
        softbr_a2dp_disconnect();
    }
    diagnosis();
    printf("sentence: end\n");
}

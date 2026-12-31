/* Preload for fwd, before libsx1302syncword.so: the LoRa service receiver of the SX1302
 * starts on FANET (868.2 MHz, SF7, 250 kHz, sync word F1). Set before the chip runs,
 * because it goes deaf when these values are changed later. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include "loragw_hal.h"
#include "loragw_reg.h"

int lgw_rxif_setconf(uint8_t chain, struct lgw_conf_rxif_s *c)
{
    int (*real)(uint8_t, struct lgw_conf_rxif_s *) = dlsym(RTLD_NEXT, "lgw_rxif_setconf");
    if (chain == 8) {
        c->enable = true;
        c->rf_chain = 1; /* 868.5 MHz */
        c->freq_hz = -300000;
        c->bandwidth = BW_250KHZ;
        c->datarate = DR_LORA_SF7;
    }
    return real(chain, c);
}

int sx1302_lora_syncword(bool public, uint8_t sf)
{
    int (*real)(bool, uint8_t) = dlsym(RTLD_NEXT, "sx1302_lora_syncword");
    int err = real(public, sf);
    err |= lgw_reg_w(SX1302_REG_RX_TOP_LORA_SERVICE_FSK_FRAME_SYNCH0_PEAK1_POS, 2 * 0xF);
    err |= lgw_reg_w(SX1302_REG_RX_TOP_LORA_SERVICE_FSK_FRAME_SYNCH1_PEAK2_POS, 2 * 0x1);
    err |= lgw_reg_w(SX1302_REG_RX_TOP_LORA_SERVICE_FSK_TXRX_CFG1_PPM_OFFSET, 0);
    printf("INFO: service receiver starts on FANET\n");
    return err ? -1 : 0;
}

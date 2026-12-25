include $(sort $(wildcard $(BR2_EXTERNAL_ALBERTOS_PATH)/package/*/*.mk))

# Échange deux fichiers d'un coup, pour albertos-chargeur. Buildroot n'a pas d'option pour lui.
UTIL_LINUX_CONF_OPTS += --enable-exch

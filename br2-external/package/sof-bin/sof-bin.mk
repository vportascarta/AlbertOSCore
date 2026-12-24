################################################################################
#
# sof-bin
#
################################################################################

SOF_BIN_VERSION = 2026.09.2
SOF_BIN_SOURCE = sof-bin-$(SOF_BIN_VERSION).tar.gz
SOF_BIN_SITE = https://github.com/thesofproject/sof-bin/releases/download/v$(SOF_BIN_VERSION)
SOF_BIN_LICENSE = BSD-3-Clause, ISC, MIT, Intel (microgiciels)
SOF_BIN_LICENSE_FILES = LICENCE.Intel README.Intel

# Les .ldc ne servent qu'à lire les traces de débogage, et imx vise d'autres puces.
define SOF_BIN_INSTALL_TARGET_CMDS
	mkdir -p $(TARGET_DIR)/lib/firmware/intel
	for dossier in sof sof-tplg sof-ipc4 sof-ipc4-tplg sof-ipc4-lib sof-ace-tplg; do \
		rm -rf $(TARGET_DIR)/lib/firmware/intel/$$dossier && \
		cp -a $(@D)/$$dossier $(TARGET_DIR)/lib/firmware/intel/ || exit 1; \
	done
	find $(TARGET_DIR)/lib/firmware/intel/sof* '(' -name '*.ldc' -o -name '*imx*' ')' -delete
endef

$(eval $(generic-package))

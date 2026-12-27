################################################################################
#
# albertos-engines
#
################################################################################

ALBERTOS_ENGINES_VERSION = local
ALBERTOS_ENGINES_SITE = $(BR2_EXTERNAL_ALBERTOS_PATH)/..
ALBERTOS_ENGINES_SITE_METHOD = local
ALBERTOS_ENGINES_LICENSE = GPL-3.0, Apache-2.0 (sherpa-onnx), MIT (ONNX Runtime)
ALBERTOS_ENGINES_LICENSE_FILES = LICENSE
ALBERTOS_ENGINES_DEPENDENCIES = host-rustc espeak-ng
# Les fiches de tous les crates : Cargo les lit pour trouver celui des messages.
ALBERTOS_ENGINES_OVERRIDE_SRCDIR_RSYNC_EXCLUSIONS = \
	--exclude=/engines/target \
	--include=/LICENSE --include=/Cargo.toml --include=/crates --include=/crates/** \
	--include=/engines --include=/engines/** --include=/vendor --include=/vendor/** --exclude=*

# ONNX Runtime et sherpa-onnx, déjà compilés par leurs auteurs. La version suit celle
# d'engines/Cargo.toml.
ALBERTOS_ENGINES_SHERPA = sherpa-onnx-v2.0.4-linux-x64-static-lib
ALBERTOS_ENGINES_EXTRA_DOWNLOADS = \
	https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.4/$(ALBERTOS_ENGINES_SHERPA).tar.bz2

define ALBERTOS_ENGINES_EXTRACT_SHERPA
	rm -rf $(@D)/sherpa && mkdir $(@D)/sherpa
	$(TAR) -C $(@D)/sherpa --strip-components=1 -xf \
		$(ALBERTOS_ENGINES_DL_DIR)/$(ALBERTOS_ENGINES_SHERPA).tar.bz2
endef
ALBERTOS_ENGINES_POST_RSYNC_HOOKS += ALBERTOS_ENGINES_EXTRACT_SHERPA

ALBERTOS_ENGINES_CARGO = \
	cd $(@D)/engines && $(TARGET_MAKE_ENV) $(TARGET_CONFIGURE_OPTS) $(PKG_CARGO_ENV) \
	SHERPA_ONNX_LIB_DIR=$(@D)/sherpa/lib ORT_LIB_PATH=$(@D)/sherpa/lib cargo

define ALBERTOS_ENGINES_BUILD_CMDS
	$(ALBERTOS_ENGINES_CARGO) fetch --locked
	$(ALBERTOS_ENGINES_CARGO) build --release --offline --locked
endef

define ALBERTOS_ENGINES_INSTALL_TARGET_CMDS
	$(INSTALL) -D -m 0755 $(@D)/engines/target/$(RUSTC_TARGET_NAME)/release/albertos-engines \
		$(TARGET_DIR)/usr/bin/albertos-engines
endef

define ALBERTOS_ENGINES_INSTALL_INIT_SYSTEMD
	$(INSTALL) -D -m 0644 $(ALBERTOS_ENGINES_PKGDIR)/albertos-engines.socket \
		$(TARGET_DIR)/usr/lib/systemd/system/albertos-engines.socket
	$(INSTALL) -D -m 0644 $(ALBERTOS_ENGINES_PKGDIR)/albertos-engines@.service \
		$(TARGET_DIR)/usr/lib/systemd/system/albertos-engines@.service
endef

$(eval $(generic-package))

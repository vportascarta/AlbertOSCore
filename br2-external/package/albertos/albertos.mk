################################################################################
#
# albertos
#
################################################################################

ALBERTOS_VERSION = local
ALBERTOS_SITE = $(BR2_EXTERNAL_ALBERTOS_PATH)/..
ALBERTOS_SITE_METHOD = local
ALBERTOS_LICENSE = GPL-3.0
ALBERTOS_LICENSE_FILES = LICENSE
ALBERTOS_DEPENDENCIES = host-pkgconf host-rustc alsa-lib libinput libxkbcommon systemd xkeyboard-config
# Seulement ce qui se compile : le dépôt contient aussi Buildroot et ses sorties.
ALBERTOS_OVERRIDE_SRCDIR_RSYNC_EXCLUSIONS = \
	--include=/LICENSE --include=/Cargo.toml --include=/Cargo.lock --include=/crates --include=/crates/** \
	--include=/wit --include=/wit/** --include=/lang --include=/lang/** \
	--include=/vendor --include=/vendor/** --exclude=*

ALBERTOS_CARGO = \
	cd $(@D) && $(TARGET_MAKE_ENV) $(TARGET_CONFIGURE_OPTS) $(PKG_CARGO_ENV) cargo

# Une source locale n'a pas de dépendances embarquées : Cargo.lock en fixe les
# versions et les empreintes.
define ALBERTOS_BUILD_CMDS
	$(ALBERTOS_CARGO) fetch --locked
	$(ALBERTOS_CARGO) build --release --offline --locked \
		-p albertos -p albertos-decoder --no-default-features --features albertos/device
endef

define ALBERTOS_INSTALL_TARGET_CMDS
	$(INSTALL) -D -m 0755 $(@D)/target/$(RUSTC_TARGET_NAME)/release/albertos \
		$(TARGET_DIR)/usr/bin/albertos
	$(INSTALL) -D -m 0755 $(@D)/target/$(RUSTC_TARGET_NAME)/release/albertos-decoder \
		$(TARGET_DIR)/usr/bin/albertos-decoder
endef

define ALBERTOS_INSTALL_INIT_SYSTEMD
	$(INSTALL) -D -m 0644 $(ALBERTOS_PKGDIR)/albertos.service \
		$(TARGET_DIR)/usr/lib/systemd/system/albertos.service
	$(INSTALL) -D -m 0644 $(ALBERTOS_PKGDIR)/albertos-decoder.socket \
		$(TARGET_DIR)/usr/lib/systemd/system/albertos-decoder.socket
	$(INSTALL) -D -m 0644 $(ALBERTOS_PKGDIR)/albertos-decoder@.service \
		$(TARGET_DIR)/usr/lib/systemd/system/albertos-decoder@.service
endef

# Un compte de plus va à la fin : leurs numéros suivent cet ordre, et /data les garde.
define ALBERTOS_USERS
	albertos -1 albertos -1 * /data/albertos - audio,input,video AlbertOS
	media -1 albertos -1 * - - - Dossier partagé
	decodeur -1 albertos -1 * - - - Lecture des médias
	moteurs -1 albertos -1 * - - - Voix dans l'appareil
endef

$(eval $(generic-package))

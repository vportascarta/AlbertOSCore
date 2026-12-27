################################################################################
#
# espeak-ng
#
################################################################################

ESPEAK_NG_VERSION = 1.52.0
ESPEAK_NG_SITE = $(call github,espeak-ng,espeak-ng,$(ESPEAK_NG_VERSION))
ESPEAK_NG_LICENSE = GPL-3.0+
ESPEAK_NG_LICENSE_FILES = COPYING
ESPEAK_NG_DEPENDENCIES = host-espeak-ng

# On ne lui demande que la prononciation : ni son, ni voix. SONIC_* évite qu'il aille
# chercher sonic sur Internet pendant la compilation.
ESPEAK_NG_OPTS = \
	-DSONIC_LIB=sonic -DSONIC_INC=/ -DUSE_LIBSONIC=OFF \
	-DUSE_MBROLA=OFF -DUSE_LIBPCAUDIO=OFF -DUSE_ASYNC=OFF \
	-DUSE_KLATT=OFF -DUSE_SPEECHPLAYER=OFF
ESPEAK_NG_CONF_OPTS = $(ESPEAK_NG_OPTS) -DBUILD_SHARED_LIBS=ON
HOST_ESPEAK_NG_CONF_OPTS = $(ESPEAK_NG_OPTS)

# Ses données se compilent avec le programme lui-même, qui ne tourne pas ici quand il est
# fait pour l'appareil : elles viennent de la version de l'hôte.
ESPEAK_NG_LANGUES = en es fr it pt

define ESPEAK_NG_BUILD_CMDS
	$(TARGET_MAKE_ENV) $(BR2_CMAKE) --build $(ESPEAK_NG_BUILDDIR) --target espeak-ng -j $(PARALLEL_JOBS)
endef

define ESPEAK_NG_INSTALL_TARGET_CMDS
	mkdir -p $(TARGET_DIR)/usr/lib $(TARGET_DIR)/usr/share
	cp -a $(ESPEAK_NG_BUILDDIR)/src/libespeak-ng/libespeak-ng.so.* $(TARGET_DIR)/usr/lib/
	rm -rf $(TARGET_DIR)/usr/share/espeak-ng-data
	cp -a $(HOST_DIR)/share/espeak-ng-data $(TARGET_DIR)/usr/share/
	cd $(TARGET_DIR)/usr/share/espeak-ng-data && \
		find . -name '*_dict' $(foreach langue,$(ESPEAK_NG_LANGUES),! -name $(langue)_dict) -delete
endef

$(eval $(cmake-package))
$(eval $(host-cmake-package))

################################################################################
#
# sherpa-onnx
#
################################################################################

# La même version que dans engines/Cargo.toml.
SHERPA_ONNX_VERSION = 2.0.4
SHERPA_ONNX_SOURCE = sherpa-onnx-v$(SHERPA_ONNX_VERSION)-linux-x64-static-lib.tar.bz2
SHERPA_ONNX_SITE = https://github.com/k2-fsa/sherpa-onnx/releases/download/v$(SHERPA_ONNX_VERSION)
SHERPA_ONNX_LICENSE = Apache-2.0, MIT (ONNX Runtime)
SHERPA_ONNX_INSTALL_TARGET = NO

$(eval $(generic-package))

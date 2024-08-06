# Build windows
cargo build --target=x86_64-pc-windows-gnu --release

# Build windows with fee
cargo build --target=x86_64-pc-windows-gnu --cfg fee --release

# Build android
env CC_aarch64-linux-android=/usr/local/android/android-ndk-r26d/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android29-clang AR_aarch64-linux-android=/usr/local/android/android-ndk-r26d/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-ar cargo build --target=aarch64-linux-android --release

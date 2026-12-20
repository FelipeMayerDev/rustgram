cmake_minimum_required(VERSION 3.20)
project(voip_tgcalls LANGUAGES C CXX)

if(NOT DEFINED TGCALLS_ROOT)
  message(FATAL_ERROR "Pass -DTGCALLS_ROOT=/path/to/TelegramMessenger/tgcalls")
endif()
execute_process(
  COMMAND git -C "${TGCALLS_ROOT}" rev-parse HEAD
  OUTPUT_VARIABLE TGCALLS_ACTUAL_REVISION
  OUTPUT_STRIP_TRAILING_WHITESPACE
  COMMAND_ERROR_IS_FATAL ANY)
if(NOT TGCALLS_ACTUAL_REVISION STREQUAL "f0bffbb7ba91a4b95136f9bd9354d3eae9226b7a")
  message(FATAL_ERROR "Expected tgcalls revision f0bffbb7ba91a4b95136f9bd9354d3eae9226b7a, got ${TGCALLS_ACTUAL_REVISION}")
endif()

find_package(tg_owt CONFIG REQUIRED)
find_package(Threads REQUIRED)
if(WIN32)
  set(TGCALLS_EXTERNAL_LIBRARIES "" CACHE STRING "MSVC .lib dependencies used by the matching tdesktop build")
  if(NOT TGCALLS_EXTERNAL_LIBRARIES)
    message(FATAL_ERROR "Pass TGCALLS_EXTERNAL_LIBRARIES from the matching tdesktop Windows link recipe")
  endif()
else()
  find_package(PkgConfig REQUIRED)
  pkg_check_modules(TELEGRAM_EXTERNAL REQUIRED IMPORTED_TARGET
    libavcodec libavformat libavutil libswresample libswscale opus rnnoise openssl zlib)
endif()

set(TGCALLS_SOURCES
  tgcalls/AudioDeviceHelper.cpp
  tgcalls/ChannelManager.cpp
  tgcalls/CodecSelectHelper.cpp
  tgcalls/CryptoHelper.cpp
  tgcalls/EncryptedConnection.cpp
  tgcalls/FakeAudioDeviceModule.cpp
  tgcalls/FieldTrialsConfig.cpp
  tgcalls/Instance.cpp
  tgcalls/InstanceImpl.cpp
  tgcalls/LogSinkImpl.cpp
  tgcalls/Manager.cpp
  tgcalls/MediaManager.cpp
  tgcalls/Message.cpp
  tgcalls/NetworkManager.cpp
  tgcalls/SctpDataChannelProviderInterfaceImpl.cpp
  tgcalls/StaticThreads.cpp
  tgcalls/TurnCustomizerImpl.cpp
  tgcalls/VideoCaptureInterface.cpp
  tgcalls/VideoCaptureInterfaceImpl.cpp
  tgcalls/utils/gzip.cpp
  tgcalls/v2/ContentNegotiation.cpp
  tgcalls/v2/CustomDcSctpSocket.cpp
  tgcalls/v2/DirectNetworkingImpl.cpp
  tgcalls/v2/ExternalSignalingConnection.cpp
  tgcalls/v2/InstanceV2Impl.cpp
  tgcalls/v2/InstanceV2ReferenceImpl.cpp
  tgcalls/v2/MtProtoIceTransport.cpp
  tgcalls/v2/NativeNetworkingImpl.cpp
  tgcalls/v2/RawTcpSocket.cpp
  tgcalls/v2/ReflectorPort.cpp
  tgcalls/v2/ReflectorRelayPortFactory.cpp
  tgcalls/v2/Signaling.cpp
  tgcalls/v2/SignalingConnection.cpp
  tgcalls/v2/SignalingEncryption.cpp
  tgcalls/v2/SignalingSctpConnection.cpp
  tgcalls/desktop_capturer/DesktopCaptureSource.cpp
  tgcalls/desktop_capturer/DesktopCaptureSourceHelper.cpp
  tgcalls/desktop_capturer/DesktopCaptureSourceManager.cpp
  tgcalls/group/AVIOContextImpl.cpp
  tgcalls/group/AudioStreamingPart.cpp
  tgcalls/group/AudioStreamingPartInternal.cpp
  tgcalls/group/AudioStreamingPartPersistentDecoder.cpp
  tgcalls/group/GroupInstanceCustomImpl.cpp
  tgcalls/group/GroupJoinPayloadInternal.cpp
  tgcalls/group/GroupNetworkManager.cpp
  tgcalls/group/StreamingAudioRenderer.cpp
  tgcalls/group/StreamingMediaContext.cpp
  tgcalls/group/VideoStreamingPart.cpp
  tgcalls/platform/tdesktop/DesktopInterface.cpp
  tgcalls/platform/tdesktop/VideoCapturerInterfaceImpl.cpp
  tgcalls/platform/tdesktop/VideoCapturerTrackSource.cpp
  tgcalls/platform/tdesktop/VideoCameraCapturer.cpp
  tgcalls/third-party/json11.cpp)
list(TRANSFORM TGCALLS_SOURCES PREPEND "${TGCALLS_ROOT}/")

add_library(voip_tgcalls STATIC ${TGCALLS_SOURCES})
target_include_directories(voip_tgcalls PUBLIC "${TGCALLS_ROOT}" "${TGCALLS_ROOT}/tgcalls")
target_compile_features(voip_tgcalls PUBLIC cxx_std_20)
target_compile_definitions(voip_tgcalls
  PUBLIC TGCALLS_USE_STD_OPTIONAL
  PRIVATE WEBRTC_APP_TDESKTOP RTC_ENABLE_H265 RTC_ENABLE_VP9)
if(WIN32)
  target_compile_definitions(voip_tgcalls PRIVATE WEBRTC_WIN)
elseif(UNIX)
  target_compile_definitions(voip_tgcalls PRIVATE WEBRTC_POSIX WEBRTC_LINUX)
endif()
target_link_libraries(voip_tgcalls PUBLIC tg_owt::tg_owt Threads::Threads)
if(WIN32)
  target_link_libraries(voip_tgcalls PUBLIC ${TGCALLS_EXTERNAL_LIBRARIES})
else()
  target_link_libraries(voip_tgcalls PUBLIC PkgConfig::TELEGRAM_EXTERNAL)
endif()

option(VOIP_BUILD_LOOPBACK_TESTS "Build local synthetic-audio loopback integration test" OFF)
if(VOIP_BUILD_LOOPBACK_TESTS)
  enable_testing()
  add_executable(voip_loopback_test
    "${TGCALLS_ROOT}/tgcalls/FakeAudioDeviceModule.cpp"
    ../loopback_test.cpp)
  target_include_directories(voip_loopback_test PRIVATE "${TGCALLS_ROOT}/tgcalls")
  target_compile_features(voip_loopback_test PRIVATE cxx_std_20)
  target_compile_definitions(voip_loopback_test PRIVATE WEBRTC_APP_TDESKTOP)
  if(WIN32)
    target_compile_definitions(voip_loopback_test PRIVATE WEBRTC_WIN)
  else()
    target_compile_definitions(voip_loopback_test PRIVATE WEBRTC_POSIX WEBRTC_LINUX)
  endif()
  target_link_libraries(voip_loopback_test PRIVATE voip_tgcalls)
  add_test(NAME voip_loopback_test COMMAND voip_loopback_test)
  set_tests_properties(voip_loopback_test PROPERTIES TIMEOUT 40)
endif()

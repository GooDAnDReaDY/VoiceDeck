// System-audio capture for macOS through ScreenCaptureKit (macOS 13+).
// A serial queue receives Float32 PCM buffers; the Rust side gets interleaved
// stereo frames through a C callback (vd_system_audio_start/stop).
//
// ScreenCaptureKit is weak-linked (build.rs) so the app still launches on
// macOS 11/12, where vd_system_audio_available() reports false and start
// returns a clear error.

#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <CoreMedia/CoreMedia.h>
#import <CoreAudio/CoreAudio.h>
#import <CoreGraphics/CoreGraphics.h>
#include <dispatch/dispatch.h>
#include <stdlib.h>
#include <string.h>

typedef void (*vd_audio_samples_cb)(const float *samples, size_t frames, int channels, void *ctx);
typedef void (*vd_audio_status_cb)(int ok, const char *message, void *ctx);

// Callback context owned by the capture generation. Every callback runs under
// @synchronized(sink); close marks the sink closed under the same lock, so once
// close returns no callback can touch the Rust context freed right after
// vd_system_audio_stop(). Completion blocks may still fire later, but they see
// closed/generation mismatch and do nothing.
@interface VDAudioSink : NSObject
@property (nonatomic) vd_audio_samples_cb onSamples;
@property (nonatomic) void *samplesCtx;
@property (nonatomic) vd_audio_status_cb onStatus;
@property (nonatomic) void *statusCtx;
@property (nonatomic) int generation;
@property (nonatomic) BOOL closed;
- (void)close;
- (void)emitSamples:(const float *)samples frames:(size_t)frames channels:(int)channels;
- (void)emitStatus:(int)ok message:(const char *)message;
@end

@implementation VDAudioSink

- (void)close {
    @synchronized(self) {
        self.closed = YES;
        self.onSamples = NULL;
        self.onStatus = NULL;
        self.samplesCtx = NULL;
        self.statusCtx = NULL;
    }
}

- (void)emitSamples:(const float *)samples frames:(size_t)frames channels:(int)channels {
    @synchronized(self) {
        vd_audio_samples_cb callback = self.onSamples;
        if (self.closed || callback == NULL) {
            return;
        }
        callback(samples, frames, channels, self.samplesCtx);
    }
}

- (void)emitStatus:(int)ok message:(const char *)message {
    @synchronized(self) {
        vd_audio_status_cb callback = self.onStatus;
        if (self.closed || callback == NULL) {
            return;
        }
        callback(ok, message != NULL ? message : "", self.statusCtx);
    }
}

@end

API_AVAILABLE(macos(13.0))
@interface VDAudioOutput : NSObject <SCStreamOutput, SCStreamDelegate>
@property (nonatomic, strong) VDAudioSink *sink;
@property (nonatomic) int generation;
@end

@implementation VDAudioOutput

- (void)stream:(SCStream *)stream
    didOutputSampleBuffer:(CMSampleBufferRef)sampleBuffer
                   ofType:(SCStreamOutputType)type {
    (void)stream;
    if (type != SCStreamOutputTypeAudio || sampleBuffer == NULL) {
        return;
    }
    VDAudioSink *sink = self.sink;
    if (sink == nil) {
        return;
    }
    CMFormatDescriptionRef format = CMSampleBufferGetFormatDescription(sampleBuffer);
    if (format == NULL) {
        return;
    }
    const AudioStreamBasicDescription *asbd =
        CMAudioFormatDescriptionGetStreamBasicDescription(format);
    if (asbd == NULL) {
        return;
    }
    if ((asbd->mFormatFlags & kAudioFormatFlagIsFloat) == 0 || asbd->mBitsPerChannel != 32) {
        return;
    }
    int channels = (int)asbd->mChannelsPerFrame;
    if (channels <= 0) {
        channels = 1;
    }
    size_t list_size =
        sizeof(AudioBufferList) + (size_t)(channels - 1) * sizeof(AudioBuffer);
    AudioBufferList *list = (AudioBufferList *)calloc(1, list_size);
    if (list == NULL) {
        return;
    }
    CMBlockBufferRef block = NULL;
    size_t expected = list_size;
    OSStatus status = CMSampleBufferGetAudioBufferListWithRetainedBlockBuffer(
        sampleBuffer, &expected, list, list_size, NULL, NULL,
        kCMSampleBufferFlag_AudioBufferList_Assure16ByteAlignment, &block);
    if (status != noErr) {
        free(list);
        return;
    }
    if (list->mNumberBuffers == 1) {
        const float *data = (const float *)list->mBuffers[0].mData;
        size_t frames = list->mBuffers[0].mDataByteSize / (sizeof(float) * (size_t)channels);
        if (data != NULL && frames > 0) {
            [sink emitSamples:data frames:frames channels:channels];
        }
    } else {
        // Planar float buffers: interleave for the shared pipeline.
        size_t frames = list->mBuffers[0].mDataByteSize / sizeof(float);
        float *mixed = (float *)malloc(frames * (size_t)channels * sizeof(float));
        if (mixed != NULL) {
            for (size_t frame = 0; frame < frames; frame++) {
                for (int channel = 0; channel < channels; channel++) {
                    NSUInteger index = (NSUInteger)channel;
                    if (index >= list->mNumberBuffers) {
                        index = 0;
                    }
                    const float *source = (const float *)list->mBuffers[index].mData;
                    mixed[frame * (size_t)channels + (size_t)channel] =
                        source != NULL ? source[frame] : 0.0f;
                }
            }
            [sink emitSamples:mixed frames:frames channels:channels];
            free(mixed);
        }
    }
    if (block != NULL) {
        CFRelease(block);
    }
    free(list);
}

- (void)stream:(SCStream *)stream didStopWithError:(NSError *)error {
    (void)stream;
    if (@available(macOS 13.0, *)) {
        VDAudioSink *sink = self.sink;
        if (sink == nil) {
            return;
        }
        const char *message = error != nil ? [[error localizedDescription] UTF8String]
                                           : "system audio capture stopped";
        [sink emitStatus:0 message:message];
    }
}

@end

static SCStream *g_stream = nil;
static VDAudioOutput *g_output = nil;
static VDAudioSink *g_sink = nil;
static dispatch_queue_t g_queue = nil;
static int g_generation = 0;

bool vd_system_audio_available(void) {
    if (@available(macOS 13.0, *)) {
        return true;
    }
    return false;
}

// Must be called with @synchronized([VDAudioOutput class]) held.
static void vd_mark_generation_stopped_locked(void) {
    if (@available(macOS 13.0, *)) {
        g_generation++;
        SCStream *stream = g_stream;
        VDAudioSink *sink = g_sink;
        dispatch_queue_t queue = g_queue;
        g_stream = nil;
        g_output = nil;
        g_sink = nil;
        g_queue = nil;
        if (sink != nil) {
            [sink close];
        }
        if (stream != nil) {
            dispatch_semaphore_t semaphore = dispatch_semaphore_create(0);
            [stream stopCaptureWithCompletionHandler:^(NSError *error) {
                (void)error;
                dispatch_semaphore_signal(semaphore);
            }];
            dispatch_semaphore_wait(
                semaphore, dispatch_time(DISPATCH_TIME_NOW, (int64_t)(2 * NSEC_PER_SEC)));
        }
        if (queue != nil) {
            // Drain sample callbacks already queued; they see the sink closed.
            // The completion blocks cannot call Rust: the sink is closed under
            // its own lock before we return, so the Rust context may be freed.
            dispatch_sync(queue, ^{
            });
        }
    } else {
        g_generation++;
    }
}

// Stop the current capture only if `generation` is still the active one. An
// old Rust loop exiting late cannot stop a newer capture that already started.
void vd_system_audio_stop(int generation) {
    if (generation <= 0) {
        return;
    }
    if (@available(macOS 13.0, *)) {
        @synchronized([VDAudioOutput class]) {
            if (generation != g_generation) {
                return;
            }
            vd_mark_generation_stopped_locked();
        }
    }
}

int vd_system_audio_start(vd_audio_samples_cb on_samples, void *samples_ctx,
                          vd_audio_status_cb on_status, void *status_ctx,
                          int *out_generation) {
    if (out_generation != NULL) {
        *out_generation = 0;
    }
    if (@available(macOS 13.0, *)) {
        @synchronized([VDAudioOutput class]) {
            vd_mark_generation_stopped_locked();
        }
        VDAudioSink *sink = [[VDAudioSink alloc] init];
        sink.onSamples = on_samples;
        sink.samplesCtx = samples_ctx;
        sink.onStatus = on_status;
        sink.statusCtx = status_ctx;
        if (!CGPreflightScreenCaptureAccess()) {
            CGRequestScreenCaptureAccess();
            [sink emitStatus:0
                     message:"Screen Recording permission is required: System Settings -> "
                             "Privacy & Security -> Screen Recording"];
            [sink close];
            return -1;
        }
        int generation = 0;
        @synchronized([VDAudioOutput class]) {
            generation = ++g_generation;
            g_sink = sink;
        }
        sink.generation = generation;
        VDAudioOutput *output = [[VDAudioOutput alloc] init];
        output.sink = sink;
        output.generation = generation;
        dispatch_queue_t queue =
            dispatch_queue_create("dev.voicedeck.system-audio", DISPATCH_QUEUE_SERIAL);
        if (out_generation != NULL) {
            *out_generation = generation;
        }
        [SCShareableContent
            getShareableContentWithCompletionHandler:^(SCShareableContent *content,
                                                       NSError *contentError) {
              @synchronized([VDAudioOutput class]) {
                  if (generation != g_generation) {
                      return;
                  }
              }
              if (contentError != nil || content == nil || content.displays.count == 0) {
                  [sink emitStatus:0
                           message:contentError != nil
                                       ? [[contentError localizedDescription] UTF8String]
                                       : "no display is available for system audio capture"];
                  return;
              }
              SCDisplay *display = content.displays.firstObject;
              SCContentFilter *filter =
                  [[SCContentFilter alloc] initWithDisplay:display excludingWindows:@[]];
              SCStreamConfiguration *config = [[SCStreamConfiguration alloc] init];
              config.capturesAudio = YES;
              config.excludesCurrentProcessAudio = YES;
              config.sampleRate = 48000;
              config.channelCount = 2;
              config.width = 2;
              config.height = 2;
              config.minimumFrameInterval = CMTimeMake(1, 1);
              config.showsCursor = NO;
              SCStream *stream = [[SCStream alloc] initWithFilter:filter
                                                      configuration:config
                                                           delegate:output];
              NSError *addError = nil;
              if (![stream addStreamOutput:output
                                      type:SCStreamOutputTypeAudio
                        sampleHandlerQueue:queue
                                     error:&addError]) {
                  [sink emitStatus:0
                           message:addError != nil
                                       ? [[addError localizedDescription] UTF8String]
                                       : "cannot add the audio stream output"];
                  return;
              }
              @synchronized([VDAudioOutput class]) {
                  if (generation != g_generation) {
                      [stream stopCaptureWithCompletionHandler:^(NSError *stopError) {
                        (void)stopError;
                      }];
                      return;
                  }
                  g_stream = stream;
                  g_output = output;
                  g_queue = queue;
              }
              [stream startCaptureWithCompletionHandler:^(NSError *startError) {
                if (startError != nil) {
                    [sink emitStatus:0
                             message:[[startError localizedDescription] UTF8String]];
                    return;
                }
                [sink emitStatus:1 message:""];
              }];
            }];
        return 0;
    }
    if (on_status != NULL) {
        on_status(0, "system audio capture requires macOS 13 or newer", status_ctx);
    }
    return -1;
}

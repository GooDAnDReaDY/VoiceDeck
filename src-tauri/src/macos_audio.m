// System-audio capture for macOS through ScreenCaptureKit (macOS 13+).
// A serial queue receives Float32 PCM buffers; the Rust side gets interleaved
// stereo frames through a C callback (vd_system_audio_start/stop).

#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <CoreMedia/CoreMedia.h>
#import <CoreAudio/CoreAudio.h>
#import <CoreGraphics/CoreGraphics.h>
#include <dispatch/dispatch.h>
#include <stdlib.h>
#include <string.h>

// ScreenCaptureKit entry points are guarded with @available(macOS 13.0, *)
// at runtime; the deployment target is 11.0.
#pragma clang diagnostic ignored "-Wunguarded-availability-new"

typedef void (*vd_audio_samples_cb)(const float *samples, size_t frames, int channels, void *ctx);
typedef void (*vd_audio_status_cb)(int ok, const char *message, void *ctx);

@interface VDAudioOutput : NSObject <SCStreamOutput>
@property (nonatomic) vd_audio_samples_cb on_samples;
@property (nonatomic) void *samples_ctx;
@property (nonatomic) vd_audio_status_cb on_status;
@property (nonatomic) void *status_ctx;
@end

@implementation VDAudioOutput

- (void)stream:(SCStream *)stream
    didOutputSampleBuffer:(CMSampleBufferRef)sampleBuffer
                   ofType:(SCStreamOutputType)type {
    (void)stream;
    if (type != SCStreamOutputTypeAudio || sampleBuffer == NULL) {
        return;
    }
    vd_audio_samples_cb on_samples = self.on_samples;
    if (on_samples == NULL) {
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
            on_samples(data, frames, channels, self.samples_ctx);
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
            on_samples(mixed, frames, channels, self.samples_ctx);
            free(mixed);
        }
    }
    if (block != NULL) {
        CFRelease(block);
    }
    free(list);
}

@end

static SCStream *g_stream = nil;
static VDAudioOutput *g_output = nil;
static dispatch_queue_t g_queue = nil;
static int g_generation = 0;

void vd_system_audio_stop(void) {
    SCStream *stream = nil;
    VDAudioOutput *output = nil;
    dispatch_queue_t queue = nil;
    @synchronized([VDAudioOutput class]) {
        stream = g_stream;
        output = g_output;
        queue = g_queue;
        g_stream = nil;
        g_output = nil;
        g_queue = nil;
        g_generation++;
    }
    if (output != nil) {
        output.on_samples = NULL;
        output.on_status = NULL;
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
        // Drain callbacks that were already queued before returning: the Rust
        // side frees its callback context right after vd_system_audio_stop.
        dispatch_sync(queue, ^{
        });
    }
}

int vd_system_audio_start(vd_audio_samples_cb on_samples, void *samples_ctx,
                          vd_audio_status_cb on_status, void *status_ctx) {
    if (@available(macOS 13.0, *)) {
        vd_system_audio_stop();
        if (!CGPreflightScreenCaptureAccess()) {
            CGRequestScreenCaptureAccess();
            if (on_status != NULL) {
                on_status(0,
                          "Screen Recording permission is required: System Settings -> "
                          "Privacy & Security -> Screen Recording",
                          status_ctx);
            }
            return -1;
        }
        VDAudioOutput *output = [[VDAudioOutput alloc] init];
        output.on_samples = on_samples;
        output.samples_ctx = samples_ctx;
        output.on_status = on_status;
        output.status_ctx = status_ctx;
        int generation = 0;
        @synchronized([VDAudioOutput class]) {
            generation = ++g_generation;
        }
        dispatch_queue_t queue =
            dispatch_queue_create("dev.voicedeck.system-audio", DISPATCH_QUEUE_SERIAL);
        [SCShareableContent
            getShareableContentWithCompletionHandler:^(SCShareableContent *content,
                                                       NSError *contentError) {
              @synchronized([VDAudioOutput class]) {
                  if (generation != g_generation) {
                      return;
                  }
              }
              if (contentError != nil || content == nil || content.displays.count == 0) {
                  if (on_status != NULL) {
                      on_status(0,
                                contentError != nil
                                    ? [[contentError localizedDescription] UTF8String]
                                    : "no display is available for system audio capture",
                                status_ctx);
                  }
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
              SCStream *stream =
                  [[SCStream alloc] initWithFilter:filter configuration:config delegate:nil];
              NSError *addError = nil;
              if (![stream addStreamOutput:output
                                      type:SCStreamOutputTypeAudio
                        sampleHandlerQueue:queue
                                     error:&addError]) {
                  if (on_status != NULL) {
                      on_status(0,
                                addError != nil
                                    ? [[addError localizedDescription] UTF8String]
                                    : "cannot add the audio stream output",
                                status_ctx);
                  }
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
                    if (on_status != NULL) {
                        on_status(0, [[startError localizedDescription] UTF8String], status_ctx);
                    }
                    return;
                }
                if (on_status != NULL) {
                    on_status(1, "", status_ctx);
                }
              }];
            }];
        return 0;
    }
    if (on_status != NULL) {
        on_status(0, "system audio capture requires macOS 13 or newer", status_ctx);
    }
    return -1;
}

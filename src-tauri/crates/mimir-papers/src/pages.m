// Small platform bridge. The caller supplies immutable PDF bytes. Never
// navigate embedded links, run actions, unlock files, or open document URLs.
#import <PDFKit/PDFKit.h>
#import <Vision/Vision.h>

static NSString *recognize(PDFPage *page) {
    CGRect bounds = [page boundsForBox:kPDFDisplayBoxCropBox];
    if (!isfinite(bounds.size.width) || !isfinite(bounds.size.height) ||
        bounds.size.width < 1 || bounds.size.height < 1) return nil;
    CGFloat scale = 2000.0 / MAX(bounds.size.width, bounds.size.height);
    CGSize size = CGSizeMake(ceil(scale * bounds.size.width), ceil(scale * bounds.size.height));
    NSImage *image = [page thumbnailOfSize:size forBox:kPDFDisplayBoxCropBox];
    CGImageRef bitmap = [image CGImageForProposedRect:NULL context:nil hints:nil];
    if (!bitmap) return nil;
    VNRecognizeTextRequest *request = [VNRecognizeTextRequest new];
    request.recognitionLevel = VNRequestTextRecognitionLevelAccurate;
    // Do not autocorrect gene names, units, numerical data, or references.
    request.usesLanguageCorrection = NO;
    VNImageRequestHandler *handler = [[VNImageRequestHandler alloc] initWithCGImage:bitmap options:@{}];
    if (![handler performRequests:@[request] error:nil]) return nil;
    NSMutableString *text = [NSMutableString string];
    for (VNRecognizedTextObservation *line in request.results) {
        NSString *s = [line topCandidates:1].firstObject.string;
        if (s.length) [text appendFormat:@"%@\n", s];
        if (text.length > 200000) break;
    }
    return text;
}

// The callback copies a page before this page's autorelease pool drains.
// Return 0 for unreadable/restricted files. The real count lets the caller
// report a partial read instead of silently treating it as a complete one.
typedef bool (*ReceivePage)(void *, size_t, const char *, size_t, bool);
size_t mimir_pdf_pages(const unsigned char *bytes, size_t count, bool ocr,
                       void *context, ReceivePage receive) {
    @autoreleasepool {
        @try {
            NSData *data = [NSData dataWithBytesNoCopy:(void *)bytes length:count freeWhenDone:NO];
            PDFDocument *doc = [[PDFDocument alloc] initWithData:data];
            if (!doc || doc.isLocked || !doc.allowsCopying) return 0;
            NSUInteger total = doc.pageCount;
            NSUInteger scans = 0;
            NSTimeInterval deadline = NSProcessInfo.processInfo.systemUptime + 8;
            for (NSUInteger i = 0; i < MIN(total, 250); ++i) {
                @autoreleasepool {
                    if (NSProcessInfo.processInfo.systemUptime > deadline) break;
                    PDFPage *page = [doc pageAtIndex:i];
                    NSString *text = [page.string stringByTrimmingCharactersInSet:
                        NSCharacterSet.whitespaceAndNewlineCharacterSet];
                    BOOL scanned = NO;
                    if (page && ocr && text.length < 24 && scans < 12) {
                        ++scans;
                        NSString *candidate = recognize(page);
                        if (candidate.length > text.length) {
                            text = candidate;
                            scanned = YES;
                        }
                    }
                    if (text.length > 500000) break;
                    NSData *utf8 = [text dataUsingEncoding:NSUTF8StringEncoding];
                    if (!receive(context, i + 1, utf8.bytes, utf8.length, scanned)) break;
                }
            }
            return total;
        } @catch (NSException *exception) {
            return 0;
        }
    }
}

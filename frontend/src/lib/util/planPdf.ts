import { getDocument, GlobalWorkerOptions } from 'pdfjs-dist';
import workerUrl from 'pdfjs-dist/build/pdf.worker.min.mjs?url';

GlobalWorkerOptions.workerSrc = workerUrl;

export async function openPlanPdf(file: File) {
  const resources = new URL('./assets/layout-pdf/', document.baseURI);
  const task = getDocument({
    data: await file.arrayBuffer(),
    cMapUrl: new URL('cmaps/', resources).href,
    cMapPacked: true,
    standardFontDataUrl: new URL('standard_fonts/', resources).href,
    wasmUrl: new URL('wasm/', resources).href,
    iccUrl: new URL('iccs/', resources).href,
    maxImageSize: 32_000_000,
    enableXfa: false,
  });
  try {
    return { pdf: await task.promise, destroy: () => task.destroy() };
  } catch (error) {
    await task.destroy();
    throw error;
  }
}

export async function renderPlanPage(pdf: Awaited<ReturnType<typeof openPlanPdf>>['pdf'], pageNumber: number) {
  const page = await pdf.getPage(pageNumber);
  const base = page.getViewport({ scale: 1 });
  const viewport = page.getViewport({ scale: Math.min(5000 / Math.max(base.width, base.height), 4) });
  const canvas = document.createElement('canvas');
  canvas.width = Math.ceil(viewport.width);
  canvas.height = Math.ceil(viewport.height);
  try {
    await page.render({ canvas, viewport, background: '#fff' }).promise;
    const png = await new Promise<Blob>((resolve, reject) => {
      canvas.toBlob(blob => blob ? resolve(blob) : reject(new Error('The PDF page could not be saved as an image.')), 'image/png');
    });
    return png;
  } finally {
    page.cleanup();
    canvas.width = 0;
    canvas.height = 0;
  }
}
